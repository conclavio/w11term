use super::*;
use std::ops::Range;
use w11term::cpu_profile::{HotspotSort, SymbolChange, SymbolComparison};

pub enum Action {
    Open,
    Back,
    Query(String),
    Apply,
    Sort(HotspotSort),
    Page(bool),
    Select(Arc<SymbolComparison>, usize),
}

#[derive(Clone, Default)]
pub(in crate::app::flame_graph) struct ViewState {
    pub open: bool,
    pub results: Option<Arc<SymbolComparison>>,
    query: String,
    page: usize,
    pub(super) selected: Option<usize>,
    revision: u64,
}

impl ViewState {
    pub(in crate::app::flame_graph) fn set_results(&mut self, results: Arc<SymbolComparison>) {
        self.revision = self.revision.wrapping_add(1);
        self.results = Some(results);
        self.page = 0;
        self.selected = self.page_rows().next();
    }

    pub(super) fn swap_sources(&mut self, profiles: [Arc<Profile>; 2]) {
        let Some(results) = &self.results else {
            return;
        };
        let swapped = Arc::new(SymbolComparison::new(
            profiles,
            results.query(),
            results.sort(),
        ));
        let selected = self.selected_symbol().and_then(|symbol| {
            swapped
                .changes()
                .iter()
                .position(|change| swapped.symbol(change) == symbol)
        });
        self.set_results(swapped);
        if let Some(index) = selected {
            self.page = index / PAGE_SIZE;
            self.selected = Some(index);
        }
    }

    fn page_count(&self) -> usize {
        self.results.as_ref().map_or(1, |results| {
            results.changes().len().div_ceil(PAGE_SIZE).max(1)
        })
    }

    fn page_rows(&self) -> Range<usize> {
        let start = self.page * PAGE_SIZE;
        let count = self
            .results
            .as_ref()
            .map_or(0, |results| results.changes().len());
        start..(start + PAGE_SIZE).min(count)
    }

    pub(super) fn selected_frame(&self, side: usize) -> Option<usize> {
        self.results
            .as_ref()?
            .changes()
            .get(self.selected?)?
            .frame_ids()[side]
    }

    pub(in crate::app::flame_graph) fn apply(
        &mut self,
        action: Action,
    ) -> Option<(String, HotspotSort)> {
        if !self.open && !matches!(action, Action::Open) {
            return None;
        }
        match action {
            Action::Open => {
                self.open = true;
                self.results
                    .is_none()
                    .then(|| (self.query.clone(), HotspotSort::default()))
            }
            Action::Back => {
                self.open = false;
                None
            }
            Action::Query(query) => {
                self.query = query;
                None
            }
            Action::Apply => {
                let sort = self
                    .results
                    .as_ref()
                    .map(|results| results.sort())
                    .unwrap_or_default();
                self.can_apply().then(|| (self.query.clone(), sort))
            }
            Action::Sort(sort) => {
                let results = self
                    .results
                    .as_ref()
                    .filter(|results| results.sort() != sort)?;
                Some((results.query().into(), sort))
            }
            Action::Page(forward) => {
                let page = if forward {
                    (self.page + 1).min(self.page_count() - 1)
                } else {
                    self.page.saturating_sub(1)
                };
                if page != self.page {
                    self.page = page;
                    self.selected = self.page_rows().next();
                }
                None
            }
            Action::Select(results, row) => {
                if self
                    .results
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &results))
                    && self.page_rows().contains(&row)
                {
                    self.selected = Some(row);
                }
                None
            }
        }
    }

    pub(super) fn selected_symbol(&self) -> Option<&str> {
        let results = self.results.as_ref()?;
        Some(results.symbol(results.changes().get(self.selected?)?))
    }

    fn can_apply(&self) -> bool {
        self.results
            .as_ref()
            .is_none_or(|results| !results.matches_query(&self.query))
    }

    pub(super) fn focus_reviewed(&mut self, index: usize) {
        self.page = index / PAGE_SIZE;
        self.selected = Some(index);
    }

    pub(super) fn openrouter_preview(&self) -> Option<(String, ReviewSource)> {
        let results = self.results.as_ref()?;
        let [before, after] = results.totals();
        let scope = if results.matches_query("") {
            "across both captures"
        } else {
            "match the applied filter"
        };
        let preview = format!(
            "CPU symbol comparison\nBefore: {} total · After: {} total\n{} changed symbols {scope}. Counts combine all callers.\n",
            sample_count(before),
            sample_count(after),
            results.changes().len(),
        );
        ranked_review(
            preview,
            Ranking::Symbol(Arc::downgrade(results)),
            results.changes(),
            self.selected?,
            ["symbol", "symbols"],
            results.sort(),
            |text, change, limit| {
                write_preview_name(text, results.display_symbol(change), limit);
                let _ = writeln!(
                    text,
                    "{}",
                    detail(results, change, HotspotSort::SelfSamples, "Self")
                );
                let _ = writeln!(
                    text,
                    "{}",
                    detail(results, change, HotspotSort::Inclusive, "Inclusive")
                );
            },
        )
    }

    pub(super) fn fields(&self, idle: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let event = |action| {
            message(super::super::Action::Compare(super::Action::Symbols(
                action,
            )))
        };
        let command = |make_action: fn() -> Action| ctx.callback(move |_| event(make_action()));
        let active_sort = self.results.as_ref().map(|results| results.sort());
        let sort_button = |sort, label| {
            Button::new()
                .is_enabled(idle && active_sort.is_some_and(|active| active != sort))
                .on_click(ctx.callback(move |_| event(Action::Sort(sort))))
                .content(label)
        };
        let mut fields = vec![
            KeyedView::new(
                "compare-caller-paths",
                Button::new()
                    .is_enabled(idle)
                    .on_click(ctx.callback(|_| {
                        message(super::super::Action::Compare(super::Action::CallerPaths(
                            super::call_paths::Action::Open,
                        )))
                    }))
                    .content("Compare caller paths"),
            ),
            KeyedView::new(
                "symbol-sort",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        sort_button(HotspotSort::SelfSamples, "Rank by self change"),
                        sort_button(HotspotSort::Inclusive, "Rank by inclusive change"),
                    )),
            ),
            KeyedView::new(
                "symbol-filter",
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(6.0)
                    .children((
                        TextBox::new()
                            .automation_name("Filter changed CPU symbols")
                            .placeholder_text("Filter symbols")
                            .is_enabled(idle)
                            .text(&self.query)
                            .on_text_changed(
                                ctx.callback(move |query| event(Action::Query(query))),
                            ),
                        Button::new()
                            .grid_column(1)
                            .is_enabled(idle && self.can_apply())
                            .on_click(command(|| Action::Apply))
                            .content("Apply symbol filter"),
                    )),
            ),
        ];
        let Some(results) = &self.results else {
            return fields;
        };
        if results.changes().is_empty() {
            fields.push(text(
                "symbol-empty",
                if results.matches_query("") {
                    "No symbols changed in sample share."
                } else {
                    "No changed symbols match the filter."
                },
            ));
            return fields;
        }
        let pages = self.page_count();
        let count = results.changes().len();
        let unit = if count == 1 { "symbol" } else { "symbols" };
        fields.push(text(
            "symbol-count",
            format!("{count} changed {unit} · Page {} of {pages}", self.page + 1),
        ));
        if pages > 1 {
            fields.push(KeyedView::new(
                "symbol-page",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        Button::new()
                            .is_enabled(idle && self.page != 0)
                            .on_click(command(|| Action::Page(false)))
                            .content("Previous page"),
                        Button::new()
                            .is_enabled(idle && self.page + 1 < pages)
                            .on_click(command(|| Action::Page(true)))
                            .content("Next page"),
                    )),
            ));
        }
        let rows = self.page_rows();
        let selected = self
            .selected
            .filter(|row| rows.contains(row))
            .map(|row| row - rows.start);
        let first = rows.start;
        let snapshot = results.clone();
        fields.push(KeyedView::new(
            // WinUI can retain the selected item when the rows change at the same index.
            format!("changed-symbols-{}-{}", self.revision, self.page),
            ListView::new()
                .automation_name("CPU symbol changes by sample share")
                .max_height(280.0)
                .selected_index(selected)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        event(Action::Select(snapshot.clone(), first + index))
                    })
                }))
                .collection_slot(
                    ListViewSlot::Items,
                    rows.map(|index| {
                        let change = &results.changes()[index];
                        let symbol: String =
                            results.display_symbol(change).chars().take(128).collect();
                        let label = format!("{} · {symbol}", results.delta(change, results.sort()));
                        KeyedView::new(
                            index.to_string(),
                            ListViewItem::new().automation_name(&label).content(
                                TextBlock::new()
                                    .text(label)
                                    .text_trimming(TextTrimming::CharacterEllipsis),
                            ),
                        )
                    }),
                ),
        ));
        if let Some(change) = self.selected.and_then(|row| results.changes().get(row)) {
            fields.push(text(
                "symbol-self",
                detail(results, change, HotspotSort::SelfSamples, "Self"),
            ));
            fields.push(text(
                "symbol-inclusive",
                detail(results, change, HotspotSort::Inclusive, "Inclusive"),
            ));
            fields.extend(inspect_buttons(change.frame_ids(), idle, ctx));
            fields.push(review_button(idle, ctx));
        }
        fields
    }
}

pub(super) fn detail(
    comparison: &SymbolComparison,
    change: &SymbolChange,
    metric: HotspotSort,
    label: &str,
) -> String {
    metric_detail(
        change.counts(metric),
        comparison.totals(),
        comparison.delta(change, metric),
        label,
    )
}
