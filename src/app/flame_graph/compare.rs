use super::*;
use crate::app::openrouter_assistance::{
    clip,
    cpu_comparison::{Ranking, Selection, Source as ReviewSource},
};
use std::fmt::Write as _;
use w11term::cpu_profile::{Change, Comparison, FilteredComparison, HotspotSort};

pub(super) mod call_paths;
mod capture_context;
pub(super) mod symbol_view;

const PAGE_SIZE: usize = 16;
const REVIEW_OTHER_ROWS: usize = 10;

pub enum Action {
    Back,
    Swap(Arc<Comparison>),
    Query(String),
    Filter,
    Export,
    OpenRouter,
    Inspect(ProfileSide),
    Page(bool),
    Select(Arc<Comparison>, usize),
    CaptureSettingsExpanded(bool),
    VerifyReport(ProfileSide),
    Symbols(symbol_view::Action),
    CallerPaths(call_paths::Action),
}

#[derive(Clone)]
pub struct ViewState {
    pub query: String,
    pub results: FilteredComparison,
    capture_context: capture_context::Context,
    page: usize,
    selected: Option<usize>,
    pub(super) symbols: symbol_view::ViewState,
    call_paths: Option<call_paths::ViewState>,
    swapped: bool,
}

impl ViewState {
    pub(super) fn back_action(&self) -> Action {
        if self.call_paths.is_some() {
            Action::CallerPaths(call_paths::Action::Back)
        } else if self.symbols.open {
            Action::Symbols(symbol_view::Action::Back)
        } else {
            Action::Back
        }
    }

    pub(super) fn new(before: ProfileSource, after: ProfileSource) -> Self {
        let capture_context = capture_context::Context::new([before.report, after.report]);
        let comparison = Arc::new(Comparison::new(
            [before.profile, after.profile],
            [before.path, after.path],
        ));
        let results = comparison.filter("");
        Self {
            query: String::new(),
            selected: results.indices().first().copied(),
            results,
            capture_context,
            page: 0,
            symbols: symbol_view::ViewState::default(),
            call_paths: None,
            swapped: false,
        }
    }

    pub(super) fn swapped(mut self) -> Self {
        let original = self.results.comparison();
        let [before, after] = original.profiles();
        let [before_path, after_path] = original.paths();
        let profiles = [after.clone(), before.clone()];
        let comparison = Arc::new(Comparison::new(
            profiles.clone(),
            [after_path.clone(), before_path.clone()],
        ));
        let results = comparison.filter(self.results.query());
        let selected = self.selected.and_then(|id| {
            let [before, after] = original.changes().get(id)?.frame_ids();
            results
                .indices()
                .iter()
                .position(|&id| comparison.changes()[id].frame_ids() == [after, before])
        });
        self.filtered(results);
        if let Some(index) = selected {
            self.page = index / PAGE_SIZE;
            self.selected = Some(self.results.indices()[index]);
        }
        self.symbols.swap_sources(profiles.clone());
        if let Some(paths) = &mut self.call_paths {
            paths.swap_sources(profiles);
        }
        self.capture_context.reports.swap(0, 1);
        self.swapped = !self.swapped;
        self
    }

    pub(super) fn swapped_baseline(&self) -> Option<ProfileSource> {
        self.swapped.then(|| self.source(ProfileSide::Before))
    }

    pub(super) fn capture_settings_expanded(&mut self, expanded: bool) {
        self.capture_context.expanded = expanded;
    }

    pub(super) fn capture_reports(&self) -> [Option<Arc<CpuProfileCaptureReport>>; 2] {
        self.capture_context
            .reports
            .each_ref()
            .map(|source| source.as_ref().and_then(report::Source::details).cloned())
    }

    pub(super) fn take_history_report_paths(&mut self) -> [Option<PathBuf>; 2] {
        self.capture_context
            .reports
            .each_mut()
            .map(|source| source.as_mut().and_then(report::Source::take_history_path))
    }

    pub(super) fn attach_report(
        &mut self,
        side: ProfileSide,
        verified: report::Verified,
    ) -> &'static str {
        self.capture_context.reports[side.index()] = Some(report::Source::Verified(verified));
        match side {
            ProfileSide::Before => "Before capture report verified",
            ProfileSide::After => "After capture report verified",
        }
    }

    pub fn filtered(&mut self, results: FilteredComparison) {
        self.results = results;
        self.page = 0;
        self.selected = self.results.indices().first().copied();
    }

    pub(super) fn after_path(&self) -> &std::path::Path {
        &self.results.comparison().paths()[1]
    }

    pub(super) fn source(&self, side: ProfileSide) -> ProfileSource {
        let comparison = self.results.comparison();
        let side = side.index();
        ProfileSource {
            profile: comparison.profiles()[side].clone(),
            path: comparison.paths()[side].clone(),
            report: self.capture_context.reports[side].clone(),
        }
    }

    pub(super) fn selected_source(
        &self,
        side: ProfileSide,
    ) -> Option<(Arc<Profile>, PathBuf, usize)> {
        let comparison = self.results.comparison();
        let side = side.index();
        let frame = if let Some(paths) = &self.call_paths {
            paths.selected_frame(side)?
        } else if self.symbols.open {
            self.symbols.selected_frame(side)?
        } else {
            comparison.changes().get(self.selected?)?.frame_ids()[side]?
        };
        Some((
            comparison.profiles()[side].clone(),
            comparison.paths()[side].clone(),
            frame,
        ))
    }

    pub(super) fn apply_symbols(
        &mut self,
        action: symbol_view::Action,
    ) -> Option<(String, HotspotSort)> {
        if self.call_paths.is_some() {
            return None;
        }
        self.symbols.apply(action)
    }

    pub(super) fn apply_caller_paths(
        &mut self,
        action: call_paths::Action,
    ) -> Option<(String, HotspotSort)> {
        match action {
            call_paths::Action::Open => {
                if !self.symbols.open || self.call_paths.is_some() {
                    return None;
                }
                let sort = self
                    .symbols
                    .results
                    .as_ref()
                    .map(|result| result.sort())
                    .unwrap_or_default();
                let symbol = self.symbols.selected_symbol().map(str::to_owned);
                self.call_paths = Some(call_paths::ViewState::new(
                    symbol.clone().unwrap_or_default(),
                    sort,
                ));
                symbol.map(|symbol| (symbol, sort))
            }
            call_paths::Action::Back => {
                self.call_paths = None;
                None
            }
            action => self.call_paths.as_mut()?.apply(action),
        }
    }

    pub(super) fn set_caller_paths(&mut self, results: call_paths::Results) {
        if let Some(paths) = &mut self.call_paths {
            paths.set_results(results);
        }
    }

    fn can_export(&self) -> bool {
        self.call_paths.as_ref().map_or_else(
            || !self.symbols.open || self.symbols.results.is_some(),
            |paths| paths.comparison().is_some(),
        )
    }

    pub(super) fn export_writer(
        &self,
    ) -> Option<impl FnOnce(&mut std::fs::File) -> std::io::Result<()> + Send + 'static> {
        let snapshot = self.results.clone();
        let reports = self.capture_reports();
        let paths = match &self.call_paths {
            Some(view) => Some(view.comparison()?.clone()),
            None => None,
        };
        let symbols = if paths.is_none() && self.symbols.open {
            Some(self.symbols.results.as_ref()?.clone())
        } else {
            None
        };
        Some(move |output: &mut std::fs::File| {
            let reports = reports.each_ref().map(Option::as_deref);
            let sources = snapshot
                .comparison()
                .paths()
                .each_ref()
                .map(PathBuf::as_path);
            if let Some(paths) = paths {
                paths.write_json(sources, reports, 0, usize::MAX, output)
            } else if let Some(symbols) = symbols {
                symbols.write_json(sources, reports, output)
            } else {
                snapshot.write_json_with_capture_reports(output, reports)
            }
        })
    }

    fn page_rows(&self) -> &[usize] {
        let first = self.page * PAGE_SIZE;
        let indices = self.results.indices();
        &indices[first..(first + PAGE_SIZE).min(indices.len())]
    }

    fn page_count(&self) -> usize {
        self.results.indices().len().div_ceil(PAGE_SIZE).max(1)
    }

    pub fn page(&mut self, forward: bool) {
        let page = if forward {
            (self.page + 1).min(self.page_count() - 1)
        } else {
            self.page.saturating_sub(1)
        };
        if page != self.page {
            self.page = page;
            self.selected = self.page_rows().first().copied();
        }
    }

    pub fn select(&mut self, comparison: &Arc<Comparison>, id: usize) {
        if Arc::ptr_eq(self.results.comparison(), comparison) && self.page_rows().contains(&id) {
            self.selected = Some(id);
        }
    }

    pub(super) fn openrouter_preview(&self) -> Option<(String, ReviewSource)> {
        let (mut preview, mut source) = self.ranking_preview()?;
        self.capture_context.write_review(&mut preview);
        source.bind(self.results.comparison(), &preview);
        Some((preview, source))
    }

    fn ranking_preview(&self) -> Option<(String, ReviewSource)> {
        if let Some(paths) = &self.call_paths {
            return paths.openrouter_preview();
        }
        if self.symbols.open {
            return self.symbols.openrouter_preview();
        }
        let selected = self.selected?;
        let comparison = self.results.comparison();
        let selected_change = comparison.changes().get(selected)?;
        let [before, after] = comparison.totals();
        let matches = self.results.indices();
        let scope = if self.results.matches_query("") {
            "are shown"
        } else {
            "match the applied filter"
        };
        let mut preview = format!(
            "CPU profile comparison\nBefore: {} total · After: {} total\n{} of {} changed stacks {scope}.\n\nSelected stack\n",
            sample_count(before),
            sample_count(after),
            matches.len(),
            comparison.changes().len(),
        );
        let mut source = ReviewSource::new(Ranking::Stack(Arc::downgrade(comparison)));
        write_preview_stack(&mut preview, comparison, selected_change, 2048);
        source.tag(&mut preview, selected);
        if matches.len() > 1 {
            preview.push_str("\nOther matching stacks by absolute change in sample share\n");
            for &id in matches
                .iter()
                .filter(|&&id| id != selected)
                .take(REVIEW_OTHER_ROWS)
            {
                write_preview_stack(&mut preview, comparison, &comparison.changes()[id], 768);
                source.tag(&mut preview, id);
            }
            let omitted = matches.len().saturating_sub(REVIEW_OTHER_ROWS + 1);
            if omitted > 0 {
                let _ = writeln!(preview, "{omitted} additional matching stacks omitted.");
            }
        }
        Some((preview, source))
    }

    pub fn fields(
        &self,
        idle: bool,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let send = |action: fn() -> Action| {
            ctx.callback(move |_| message(super::Action::Compare(action())))
        };
        let comparison = self.results.comparison();
        let swap_revision = comparison.clone();
        let swap = ctx.callback(move |_| {
            message(super::Action::Compare(Action::Swap(swap_revision.clone())))
        });
        let showing_symbols = self.symbols.open;
        let showing_paths = self.call_paths.is_some();
        let mut fields = vec![
            KeyedView::new(
                "compare-back",
                Button::new()
                    .is_enabled(idle)
                    .on_click(send(|| Action::Back))
                    .content("Back to flame graph"),
            ),
            KeyedView::new(
                "compare-swap",
                Button::new()
                    .is_enabled(idle)
                    .on_click(swap)
                    .content("Swap profiles"),
            ),
            text("compare-before", source(comparison, 0)),
            text("compare-after", source(comparison, 1)),
            self.capture_context.view(idle, ctx),
            KeyedView::new(
                "compare-mode",
                Button::new()
                    .is_enabled(idle)
                    .on_click(ctx.callback(move |_| {
                        let action = if showing_paths {
                            Action::CallerPaths(call_paths::Action::Back)
                        } else if showing_symbols {
                            Action::Symbols(symbol_view::Action::Back)
                        } else {
                            Action::Symbols(symbol_view::Action::Open)
                        };
                        message(super::Action::Compare(action))
                    }))
                    .content(if showing_paths {
                        "Back to symbols"
                    } else if showing_symbols {
                        "Compare by call stack"
                    } else {
                        "Compare by symbol"
                    }),
            ),
            KeyedView::new(
                "compare-export",
                Button::new()
                    .is_enabled(idle && export_idle && self.can_export())
                    .on_click(send(|| Action::Export))
                    .content("Export comparison…"),
            ),
        ];
        if let Some(paths) = &self.call_paths {
            fields.extend(paths.fields(idle, ctx));
            return fields;
        }
        if showing_symbols {
            fields.extend(self.symbols.fields(idle, ctx));
            return fields;
        }
        fields.push(KeyedView::new(
            "compare-differential",
            Button::new()
                .is_enabled(idle)
                .on_click(ctx.callback(|_| message(super::Action::Differential)))
                .content("Differential flame graph"),
        ));
        if comparison.changes().is_empty() {
            fields.push(text(
                "compare-empty",
                "No changes in call stack sample shares.",
            ));
            return fields;
        }
        fields.push(KeyedView::new(
            "compare-filter",
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    TextBox::new()
                        .automation_name("Filter changed call stacks")
                        .placeholder_text("Filter by symbol")
                        .is_enabled(idle)
                        .text(&self.query)
                        .on_text_changed(ctx.callback(|query| {
                            message(super::Action::Compare(Action::Query(query)))
                        })),
                    Button::new()
                        .grid_column(1)
                        .is_enabled(idle && !self.results.matches_query(&self.query))
                        .on_click(send(|| Action::Filter))
                        .content("Apply filter"),
                )),
        ));
        if self.results.indices().is_empty() {
            fields.push(text(
                "compare-no-match",
                "No changed call stacks match the filter.",
            ));
            return fields;
        }
        fields.push(text(
            "compare-count",
            format!(
                "{} of {} changed stacks · Page {} of {}",
                self.results.indices().len(),
                comparison.changes().len(),
                self.page + 1,
                self.page_count(),
            ),
        ));
        if self.page_count() > 1 {
            fields.push(KeyedView::new(
                "compare-page",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        Button::new()
                            .is_enabled(idle && self.page > 0)
                            .on_click(send(|| Action::Page(false)))
                            .content("Previous page"),
                        Button::new()
                            .is_enabled(idle && self.page + 1 < self.page_count())
                            .on_click(send(|| Action::Page(true)))
                            .content("Next page"),
                    )),
            ));
        }
        let rows = self.page_rows().to_vec();
        let selected = rows.iter().position(|&id| Some(id) == self.selected);
        let comparison_for_event = comparison.clone();
        fields.push(KeyedView::new(
            "compare-changes",
            ListView::new()
                .automation_name("Call stack changes by sample share")
                .max_height(280.0)
                .selected_index(selected)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index
                        .and_then(|offset| rows.get(offset))
                        .map_or(Message::ControlIdle, |&id| {
                            message(super::Action::Compare(Action::Select(
                                comparison_for_event.clone(),
                                id,
                            )))
                        })
                }))
                .collection_slot(
                    ListViewSlot::Items,
                    self.page_rows().iter().map(|&id| {
                        let change = &comparison.changes()[id];
                        let (profile, frame_id) = change.stack_end(comparison);
                        let frame = profile.frame(frame_id);
                        let symbol: String = frame.name.chars().take(128).collect();
                        let caller = (frame.parent != 0).then(|| {
                            profile
                                .frame(frame.parent)
                                .name
                                .chars()
                                .take(64)
                                .collect::<String>()
                        });
                        let mut label = format!("{} · {symbol}", comparison.delta(change));
                        if let Some(caller) = caller {
                            label.push_str(" ← ");
                            label.push_str(&caller);
                        }
                        KeyedView::new(
                            id.to_string(),
                            ListViewItem::new().automation_name(&label).content(
                                TextBlock::new()
                                    .text(label)
                                    .text_trimming(TextTrimming::CharacterEllipsis),
                            ),
                        )
                    }),
                ),
        ));
        if let Some(id) = self.selected {
            let change = &comparison.changes()[id];
            fields.push(text("compare-detail", change_detail(comparison, change)));
            fields.push(KeyedView::new(
                "compare-stack",
                TextBlock::new()
                    .text(change.stack(comparison))
                    .text_wrapping(TextWrapping::Wrap)
                    .is_text_selection_enabled(true),
            ));
            fields.extend(inspect_buttons(change.frame_ids(), idle, ctx));
            fields.push(review_button(idle, ctx));
        }
        fields
    }
}

fn review_button(idle: bool, ctx: &ViewContext<TerminalApp>) -> KeyedView {
    KeyedView::new(
        "compare-review",
        Button::new()
            .is_enabled(idle)
            .on_click(ctx.callback(|_| message(super::Action::Compare(Action::OpenRouter))))
            .content("Review comparison with OpenRouter…"),
    )
}

fn inspect_buttons(
    frames: [Option<usize>; 2],
    idle: bool,
    ctx: &ViewContext<TerminalApp>,
) -> [KeyedView; 2] {
    [
        (
            ProfileSide::Before,
            "inspect-before",
            "Inspect before flame graph",
        ),
        (
            ProfileSide::After,
            "inspect-after",
            "Inspect after flame graph",
        ),
    ]
    .map(|(side, key, label)| {
        KeyedView::new(
            key,
            Button::new()
                .is_enabled(idle && frames[side.index()].is_some())
                .on_click(
                    ctx.callback(move |_| message(super::Action::Compare(Action::Inspect(side)))),
                )
                .content(label),
        )
    })
}

impl TerminalApp {
    pub(super) fn choose_cpu_comparison_report(
        &mut self,
        side: ProfileSide,
        ctx: &ComponentContext<Self>,
    ) {
        let panel = &mut self.flame_graph;
        if !panel.open {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let Some(view) = &panel.comparison else {
            return;
        };
        let comparison = view.results.comparison();
        let profile = comparison.profiles()[side.index()].clone();
        let folded = comparison.paths()[side.index()].clone();
        let picker = file_picker::Purpose::CaptureReport {
            capture: folded.clone(),
            kind: file_picker::CaptureReportKind::CpuProfile,
            save: false,
        };
        let ticket = panel.begin("Choosing a CPU profile report…");
        let rejected = message(super::Action::Finished(
            ticket.clone(),
            Err("CPU comparison report worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    let Some(file) = file_picker::pick(owner, picker)? else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let report = report::Verified::open(&profile, &folded, file.path)?;
                    Ok(Some(Outcome::ComparisonReport(side, report)))
                })()
                .map_err(|error| format!("{error:#}"));
                message(super::Action::Finished(ticket, result))
            },
            rejected,
        );
    }
}

fn change_detail(comparison: &Comparison, change: &Change) -> String {
    let count = |side| {
        let samples = change.counts()[side];
        format!(
            "{} ({:.2}%)",
            sample_count(samples),
            sample_share(samples, comparison.totals()[side]),
        )
    };
    format!(
        "Before {} · After {} · {}",
        count(0),
        count(1),
        comparison.delta(change),
    )
}

fn metric_detail(
    [before, after]: [u64; 2],
    [before_total, after_total]: [u64; 2],
    delta: String,
    label: &str,
) -> String {
    format!(
        "{label} · Before {} ({:.2}%) · After {} ({:.2}%) · {delta}",
        sample_count(before),
        sample_share(before, before_total),
        sample_count(after),
        sample_share(after, after_total),
    )
}

impl ViewState {
    fn reviewed_position(&self, ranking: &Ranking, index: usize) -> Option<usize> {
        if let Some(paths) = &self.call_paths {
            let current = paths.comparison()?;
            if let Ranking::Caller(expected) = ranking
                && expected.ptr_eq(&Arc::downgrade(current))
                && index < current.changes().len()
            {
                return Some(index);
            }
        } else if self.symbols.open {
            let current = self.symbols.results.as_ref()?;
            if let Ranking::Symbol(expected) = ranking
                && expected.ptr_eq(&Arc::downgrade(current))
                && index < current.changes().len()
            {
                return Some(index);
            }
        } else if let Ranking::Stack(expected) = ranking
            && expected.ptr_eq(&Arc::downgrade(self.results.comparison()))
        {
            return self.results.indices().binary_search(&index).ok();
        }
        None
    }

    fn inspect_change(&mut self, ranking: &Ranking, index: usize) {
        let Some(position) = self.reviewed_position(ranking, index) else {
            return;
        };
        if let Some(paths) = &mut self.call_paths {
            paths.focus_reviewed(position);
        } else if self.symbols.open {
            self.symbols.focus_reviewed(position);
        } else {
            self.page = position / PAGE_SIZE;
            self.selected = Some(index);
        }
    }
}

impl Panel {
    fn reviewing_changes(&self) -> bool {
        self.open && self.pending.is_none() && self.capture.is_none() && self.inspection.is_none()
    }

    pub(in crate::app) fn has_reviewed_change(&self, ranking: &Ranking, index: usize) -> bool {
        self.reviewing_changes()
            && self
                .comparison
                .as_ref()
                .and_then(|state| state.reviewed_position(ranking, index))
                .is_some()
    }

    pub(in crate::app) fn inspect_reviewed_change(&mut self, ranking: &Ranking, index: usize) {
        if self.reviewing_changes()
            && let Some(state) = &mut self.comparison
        {
            state.inspect_change(ranking, index);
        }
    }
}

impl Panel {
    pub(in crate::app) fn selected_review_change(
        &self,
        model: &std::sync::Weak<Comparison>,
    ) -> Option<Selection> {
        let state = self.comparison.as_ref()?;
        let comparison = state.results.comparison();
        if !self.reviewing_changes() || !model.ptr_eq(&Arc::downgrade(comparison)) {
            return None;
        }
        let (ranking, index) = if let Some(paths) = &state.call_paths {
            (
                Ranking::Caller(Arc::downgrade(paths.comparison()?)),
                paths.selected,
            )
        } else if state.symbols.open {
            (
                Ranking::Symbol(Arc::downgrade(state.symbols.results.as_ref()?)),
                state.symbols.selected?,
            )
        } else {
            (Ranking::Stack(Arc::downgrade(comparison)), state.selected?)
        };
        state.reviewed_position(&ranking, index)?;
        Some(Selection { ranking, index })
    }
}

impl Selection {
    pub(in crate::app) fn evidence(&self, hide: bool) -> Option<String> {
        let mut text = String::new();
        let omitted = "[name withheld after earlier edits]";
        match &self.ranking {
            Ranking::Stack(model) => {
                let model = model.upgrade()?;
                let change = model.changes().get(self.index)?;
                text.push_str("Exact stack · Self samples\n");
                if hide {
                    let _ = writeln!(text, "{omitted}\n{}", change_detail(&model, change));
                } else {
                    write_preview_stack(&mut text, &model, change, 2048);
                }
            }
            Ranking::Symbol(model) => {
                let model = model.upgrade()?;
                let change = model.changes().get(self.index)?;
                text.push_str("Symbol across all callers\n");
                write_preview_name(
                    &mut text,
                    if hide {
                        omitted
                    } else {
                        model.display_symbol(change)
                    },
                    2048,
                );
                for (metric, label) in [
                    (HotspotSort::SelfSamples, "Self"),
                    (HotspotSort::Inclusive, "Inclusive"),
                ] {
                    let _ = writeln!(
                        text,
                        "{}",
                        symbol_view::detail(&model, change, metric, label)
                    );
                }
            }
            Ranking::Caller(model) => {
                let model = model.upgrade()?;
                let change = model.changes().get(self.index)?;
                text.push_str("Single caller path\n");
                if hide {
                    let _ = writeln!(text, "{omitted}");
                } else {
                    write_preview_name(&mut text, &model.display_path(change, 2048), 2048);
                }
                for (_, label, metric) in call_paths::METRICS {
                    let _ = writeln!(
                        text,
                        "{}",
                        call_paths::detail(&model, change, label, metric)
                    );
                }
            }
        }
        Some(text)
    }
}

fn ranked_review<T>(
    mut preview: String,
    ranking: Ranking,
    rows: &[T],
    selected: usize,
    [singular, plural]: [&str; 2],
    sort: HotspotSort,
    write_row: impl Fn(&mut String, &T, usize),
) -> Option<(String, ReviewSource)> {
    let mut source = ReviewSource::new(ranking);
    let row = rows.get(selected)?;
    let _ = writeln!(preview, "\nSelected {singular}");
    write_row(&mut preview, row, 2048);
    source.tag(&mut preview, selected);
    if rows.len() > 1 {
        let metric = match sort {
            HotspotSort::SelfSamples => "self",
            HotspotSort::Inclusive => "inclusive",
        };
        let _ = writeln!(
            preview,
            "\nOther matching {plural} ranked by absolute change in {metric} sample share",
        );
        for (index, row) in rows
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != selected)
            .take(REVIEW_OTHER_ROWS)
        {
            write_row(&mut preview, row, 768);
            source.tag(&mut preview, index);
        }
        let omitted = rows.len().saturating_sub(REVIEW_OTHER_ROWS + 1);
        if omitted > 0 {
            let _ = writeln!(preview, "{omitted} additional matching {plural} omitted.");
        }
    }
    Some((preview, source))
}

fn write_preview_name(output: &mut String, name: &str, limit: usize) {
    let suffix = if name.len() > limit { "…" } else { "" };
    let _ = writeln!(output, "{}{suffix}", clip(name, limit));
}

fn write_preview_stack(
    output: &mut String,
    comparison: &Comparison,
    change: &Change,
    limit: usize,
) {
    let stack = change.stack(comparison);
    if stack.len() > limit {
        let (profile, frame) = change.stack_end(comparison);
        let leaf = &profile.frame(frame).name;
        let _ = writeln!(
            output,
            "{}… (leaf {})",
            clip(&stack, limit),
            clip(leaf, 256)
        );
    } else {
        let _ = writeln!(output, "{stack}");
    }
    let _ = writeln!(output, "{}", change_detail(comparison, change));
}

fn source(comparison: &Comparison, side: usize) -> String {
    let path = &comparison.paths()[side];
    let filename = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    let side_label = ["Before", "After"][side];
    format!(
        "{side_label} · {filename} · {}",
        sample_count(comparison.totals()[side])
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn parsed(input: &str, path: &str) -> ProfileSource {
        ProfileSource {
            profile: Arc::new(Profile::parse(input).unwrap()),
            path: path.into(),
            report: None,
        }
    }

    fn compare(before: &str, after: &str) -> ViewState {
        ViewState::new(parsed(before, ""), parsed(after, ""))
    }

    #[test]
    fn additional_stack_and_symbol_evidence_respect_the_name_policy() {
        let mut state = compare("app;old 2", "app;new 2");
        let mut panel = Panel {
            open: true,
            ..Panel::default()
        };
        let model = Arc::downgrade(state.results.comparison());
        panel.comparison = Some(state.clone());
        let stack = panel.selected_review_change(&model).unwrap();
        assert!(stack.evidence(false).unwrap().contains("app →"));
        assert!(!stack.evidence(true).unwrap().contains("app"));
        state.apply_symbols(symbol_view::Action::Open);
        state.symbols.set_results(Arc::new(SymbolComparison::new(
            state.results.comparison().profiles().clone(),
            "new",
            HotspotSort::SelfSamples,
        )));
        panel.comparison = Some(state.clone());
        let symbol = panel.selected_review_change(&model).unwrap();
        assert!(symbol.evidence(false).unwrap().contains("\nnew\nSelf ·"));
        assert!(symbol.evidence(true).unwrap().contains("Inclusive ·"));
        assert!(!symbol.evidence(true).unwrap().contains("new"));
        panel.comparison = Some(state.swapped());
        assert!(panel.selected_review_change(&model).is_none());
    }

    #[test]
    fn navigation_and_filter_reset_selection_to_the_current_page() {
        let before = (0..PAGE_SIZE)
            .map(|id| format!("symbol-{id} 1\n"))
            .collect::<String>();
        let mut state = compare(&before, "replacement 1");
        assert_eq!(state.page_count(), 2);
        assert_eq!(state.selected, Some(0));
        state.page(true);
        assert_eq!(state.selected, Some(PAGE_SIZE));
        state.select(&state.results.comparison().clone(), 0);
        assert_eq!(state.selected, Some(PAGE_SIZE));
        state.filtered(state.results.comparison().filter("replacement"));
        assert_eq!(state.page_count(), 1);
        assert_eq!(state.selected, Some(0));
    }

    #[test]
    fn swapping_keeps_the_selected_stack_when_a_rank_tie_reorders_rows() {
        let mut state = compare("job;left 1\njob;keep 1", "job;right 1\njob;keep 1");
        state.filtered(state.results.comparison().filter("job"));
        state.query = "draft".into();
        assert_eq!(state.selected, Some(0));
        let original = state.results.comparison();
        let selected = original.changes()[0].stack(original);

        let state = state.swapped();
        assert_eq!(state.results.query(), "job");
        assert_eq!(state.query, "draft");
        assert_eq!(state.selected, Some(1));
        let reversed = state.results.comparison();
        let change = &reversed.changes()[1];
        assert_eq!(change.stack(reversed), selected);
        assert_eq!(reversed.delta(change), "-50.00 pp");
    }

    #[test]
    fn caller_review_keeps_the_selected_path_and_bounds_the_ranked_evidence() {
        let mut before = String::new();
        for id in 0..22 {
            writeln!(before, "root;caller-{id:02}-{};lookup 1", "β".repeat(2400)).unwrap();
        }
        let mut state = ViewState::new(
            parsed(&before, "private/baseline.folded"),
            parsed(
                "root;keep;lookup 1\nroot;idle 21",
                "private/candidate.folded",
            ),
        );
        state.apply_symbols(symbol_view::Action::Open);
        let profiles = state.results.comparison().profiles().clone();
        state.symbols.set_results(Arc::new(SymbolComparison::new(
            profiles.clone(),
            "lookup",
            HotspotSort::Inclusive,
        )));
        let (symbol_preview, symbol_source) = state.openrouter_preview().unwrap();
        assert!(symbol_preview.contains("[symbol:1]"));
        assert_eq!(state.reviewed_position(&symbol_source.ranking, 0), Some(0));
        assert!(symbol_preview.contains("Selected symbol\nlookup\n"));
        assert!(!symbol_preview.contains("caller-"));
        let (symbol, sort) = state.apply_caller_paths(call_paths::Action::Open).unwrap();
        assert!(state.openrouter_preview().is_none());
        state.set_caller_paths(call_paths::Results::compare(profiles, symbol, sort));
        state.apply_caller_paths(call_paths::Action::Page(true));
        state.apply_caller_paths(call_paths::Action::Query("unapplied query".into()));
        let (preview, source) = state.openrouter_preview().unwrap();
        assert!(preview.contains("[caller:17]"));
        assert!(preview.contains("No capture reports available."));
        assert!(state.reviewed_position(&symbol_source.ranking, 0).is_none());
        state.inspect_change(&source.ranking, 0);
        assert!(
            state
                .openrouter_preview()
                .unwrap()
                .0
                .contains("Selected caller path\nroot → caller-00-")
        );
        state.inspect_change(&source.ranking, 16);
        assert_eq!(state.openrouter_preview().unwrap().0, preview);
        assert!(preview.len() < 16 * 1024);
        assert!(preview.contains("Selected caller path\nroot → caller-16-"));
        assert!(preview.contains("Symbol across all callers\nlookup\nSelf · Before 22 samples"));
        assert!(preview.contains("12 additional matching caller paths omitted."));
        assert!(preview.contains("β…\nSelf · Before 1 sample"));
        for excluded in [
            "baseline.folded",
            "candidate.folded",
            "unapplied query",
            "caller-10-",
        ] {
            assert!(!preview.contains(excluded));
        }
    }

    #[test]
    fn snapshot_exports_every_applied_match_and_keeps_original_symbols() {
        let stack_count = PAGE_SIZE + 2;
        let mut before: String = (0..stack_count)
            .map(|id| format!("parent;leaf-{id}\u{202e}symbol 1\n"))
            .collect();
        before.push_str("outside-filter 2\n");
        let mut state = ViewState::new(
            parsed(&before, "folder/before.folded"),
            parsed("new-stack 7", "folder/after.folded"),
        );
        state.filtered(state.results.comparison().filter("PARENT"));
        state.page(true);
        state.query = "typed but never applied".into();
        let comparison = state.results.comparison();
        let selected = &comparison.changes()[state.selected.unwrap()];
        let (preview, source) = state.openrouter_preview().unwrap();
        assert_eq!(
            state.reviewed_position(&source.ranking, state.selected.unwrap()),
            Some(PAGE_SIZE)
        );
        assert!(preview.contains(&format!(
            "Selected stack\n{}\n{}",
            selected.stack(comparison),
            change_detail(comparison, selected),
        )));
        assert!(preview.contains("18 of 20 changed stacks match the applied filter"));
        assert!(preview.contains("7 additional matching stacks omitted"));
        assert!(preview.contains(r"\u{202e}"));
        for omitted in [
            "before.folded",
            "after.folded",
            "typed but never applied",
            "outside-filter",
        ] {
            assert!(!preview.contains(omitted));
        }
        let snapshot = state.results.clone();
        state.filtered(state.results.comparison().filter(""));

        let mut bytes = Vec::new();
        snapshot.write_json(&mut bytes).unwrap();
        let report: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(report["schema_version"], 1);
        assert_eq!(report["filter"], "PARENT");
        assert_eq!(
            report["before"],
            json!({
                "file_name": "before.folded",
                "total_samples": stack_count + 2,
            })
        );
        assert_eq!(
            report["after"],
            json!({
                "file_name": "after.folded",
                "total_samples": 7,
            })
        );
        assert_eq!(report["total_changed_stacks"], stack_count + 2);
        let rows = report["changes"].as_array().unwrap();
        assert_eq!(rows.len(), stack_count);
        assert_eq!(rows[0]["stack"], json!(["parent", "leaf-0\u{202e}symbol"]));
        for row in rows {
            assert_eq!(row["before_samples"], 1);
            assert_eq!(row["after_samples"], 0);
            assert_eq!(row["after_percent"].as_f64().unwrap(), 0.0);
            let before_percent = row["before_percent"].as_f64().unwrap();
            let delta = row["delta_percentage_points"].as_f64().unwrap();
            assert!((before_percent + delta).abs() < 1.0e-12);
        }
    }
}
