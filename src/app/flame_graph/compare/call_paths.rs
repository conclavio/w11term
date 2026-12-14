use super::*;
use std::ops::Range;
use w11term::cpu_profile::{CallPathChange, CallPathComparison, HotspotSort};

pub enum Action {
    Open,
    Back,
    Query(String),
    Apply,
    Sort(HotspotSort),
    Page(bool),
    Select(Arc<CallPathComparison>, usize),
}

#[derive(Clone)]
pub struct Results {
    query: String,
    sort: HotspotSort,
    comparison: Option<Arc<CallPathComparison>>,
}

impl Results {
    pub(in crate::app::flame_graph) fn compare(
        profiles: [Arc<Profile>; 2],
        query: String,
        sort: HotspotSort,
    ) -> Self {
        let comparison = CallPathComparison::new(profiles, &query, sort).map(Arc::new);
        Self {
            query,
            sort,
            comparison,
        }
    }
}

#[derive(Clone)]
pub(super) struct ViewState {
    query: String,
    sort: HotspotSort,
    results: Option<Results>,
    page: usize,
    pub(super) selected: usize,
    revision: u64,
}

impl ViewState {
    pub(super) fn new(query: String, sort: HotspotSort) -> Self {
        Self {
            query,
            sort,
            results: None,
            page: 0,
            selected: 0,
            revision: 0,
        }
    }

    pub(super) fn set_results(&mut self, results: Results) {
        self.sort = results.sort;
        self.results = Some(results);
        self.page = 0;
        self.selected = 0;
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn swap_sources(&mut self, profiles: [Arc<Profile>; 2]) {
        let Some(results) = &self.results else {
            return;
        };
        let swapped = Results::compare(profiles, results.query.clone(), results.sort);
        let selected = self.comparison().and_then(|active| {
            let [before, after] = active.changes().get(self.selected)?.frame_ids();
            swapped
                .comparison
                .as_ref()?
                .changes()
                .iter()
                .position(|change| change.frame_ids() == [after, before])
        });
        self.set_results(swapped);
        if let Some(index) = selected {
            self.page = index / PAGE_SIZE;
            self.selected = index;
        }
    }

    pub(super) fn comparison(&self) -> Option<&Arc<CallPathComparison>> {
        self.results.as_ref()?.comparison.as_ref()
    }

    pub(super) fn selected_frame(&self, side: usize) -> Option<usize> {
        self.comparison()?.changes().get(self.selected)?.frame_ids()[side]
    }

    pub(super) fn focus_reviewed(&mut self, index: usize) {
        self.page = index / PAGE_SIZE;
        self.selected = index;
    }

    pub(super) fn openrouter_preview(&self) -> Option<(String, ReviewSource)> {
        let result = self.comparison()?;
        let symbol = result.display_symbol(result.changes().get(self.selected)?);
        let [before, after] = result.totals();
        let mut preview = format!(
            "CPU caller-path comparison\nBefore: {} total · After: {} total\n{} of {} caller paths changed for the exact symbol.\n\nSymbol across all callers\n",
            sample_count(before),
            sample_count(after),
            result.changes().len(),
            result.total_call_paths(),
        );
        write_preview_name(&mut preview, symbol, 256);
        for (_, label, metric) in METRICS {
            let _ = writeln!(
                preview,
                "{}",
                metric_detail(
                    result.symbol_counts(metric),
                    result.totals(),
                    result.symbol_delta(metric),
                    label,
                )
            );
        }
        ranked_review(
            preview,
            Ranking::Caller(Arc::downgrade(result)),
            result.changes(),
            self.selected,
            ["caller path", "caller paths"],
            self.sort,
            |text, change, limit| {
                write_preview_name(text, &result.display_path(change, limit), limit);
                for (_, label, metric) in METRICS {
                    let _ = writeln!(text, "{}", detail(result, change, label, metric));
                }
            },
        )
    }

    fn can_apply(&self) -> bool {
        !self.query.is_empty()
            && self
                .results
                .as_ref()
                .is_none_or(|result| result.query != self.query)
    }

    fn page_count(&self) -> usize {
        self.comparison().map_or(1, |result| {
            result.changes().len().div_ceil(PAGE_SIZE).max(1)
        })
    }

    fn page_rows(&self) -> Range<usize> {
        let start = self.page * PAGE_SIZE;
        let count = self.comparison().map_or(0, |result| result.changes().len());
        start..(start + PAGE_SIZE).min(count)
    }

    pub(super) fn apply(&mut self, action: Action) -> Option<(String, HotspotSort)> {
        match action {
            Action::Query(query) => self.query = query,
            Action::Apply if self.can_apply() => return Some((self.query.clone(), self.sort)),
            Action::Sort(sort) if sort != self.sort && self.comparison().is_some() => {
                return Some((self.results.as_ref()?.query.clone(), sort));
            }
            Action::Page(forward) => {
                let page = if forward {
                    (self.page + 1).min(self.page_count() - 1)
                } else {
                    self.page.saturating_sub(1)
                };
                if page != self.page {
                    self.page = page;
                    self.selected = self.page_rows().start;
                }
            }
            Action::Select(snapshot, index)
                if self
                    .comparison()
                    .is_some_and(|active| Arc::ptr_eq(active, &snapshot))
                    && self.page_rows().contains(&index) =>
            {
                self.selected = index;
            }
            _ => {}
        }
        None
    }

    pub(super) fn fields(&self, idle: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let event = |action| {
            message(super::super::Action::Compare(super::Action::CallerPaths(
                action,
            )))
        };
        let command = |make_action: fn() -> Action| ctx.callback(move |_| event(make_action()));
        let mut fields = vec![KeyedView::new(
            "caller-path-query",
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    TextBox::new()
                        .automation_name("Exact CPU symbol for caller paths")
                        .placeholder_text("Exact symbol name")
                        .is_enabled(idle)
                        .text(&self.query)
                        .on_text_changed(ctx.callback(move |query| event(Action::Query(query)))),
                    Button::new()
                        .grid_column(1)
                        .is_enabled(idle && self.can_apply())
                        .on_click(command(|| Action::Apply))
                        .content("Compare exact symbol"),
                )),
        )];
        let Some(result) = self.comparison() else {
            if self.results.is_some() {
                fields.push(text(
                    "caller-path-no-match",
                    "No call paths match that exact symbol in either recording.",
                ));
            }
            return fields;
        };
        let sort_button = |sort, label| {
            Button::new()
                .is_enabled(idle && self.sort != sort)
                .on_click(ctx.callback(move |_| event(Action::Sort(sort))))
                .content(label)
        };
        let pages = self.page_count();
        fields.extend([
            KeyedView::new(
                "caller-path-sort",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        sort_button(HotspotSort::SelfSamples, "Rank by self change"),
                        sort_button(HotspotSort::Inclusive, "Rank by inclusive change"),
                    )),
            ),
            text(
                "caller-path-count",
                format!(
                    "{} of {} caller paths changed · Page {} of {pages}",
                    result.changes().len(),
                    result.total_call_paths(),
                    self.page + 1
                ),
            ),
        ]);
        if pages > 1 {
            fields.push(KeyedView::new(
                "caller-path-page",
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
        let Some(change) = result.changes().get(self.selected) else {
            return fields;
        };
        let rows = self.page_rows();
        let first = rows.start;
        let snapshot = result.clone();
        fields.push(KeyedView::new(
            format!("changed-caller-paths-{}-{}", self.revision, self.page),
            ListView::new()
                .automation_name("CPU caller paths by change in sample share")
                .max_height(280.0)
                .selected_index(Some(self.selected - first))
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        event(Action::Select(snapshot.clone(), first + index))
                    })
                }))
                .collection_slot(
                    ListViewSlot::Items,
                    rows.map(|index| {
                        let change = &result.changes()[index];
                        let name = result.display_path(change, 192);
                        let label = format!("{} · {name}", result.delta(change, self.sort));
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
        fields.push(KeyedView::new(
            "caller-path-selection",
            TextBlock::new()
                .text(result.display_path(change, 32768))
                .text_wrapping(TextWrapping::Wrap)
                .is_text_selection_enabled(true),
        ));
        for (key, label, metric) in METRICS {
            fields.push(text(key, detail(result, change, label, metric)));
        }
        fields.extend(inspect_buttons(change.frame_ids(), idle, ctx));
        fields.push(review_button(idle, ctx));
        fields
    }
}

pub(super) const METRICS: [(&str, &str, HotspotSort); 2] = [
    ("caller-path-self", "Self", HotspotSort::SelfSamples),
    ("caller-path-inclusive", "Inclusive", HotspotSort::Inclusive),
];

pub(super) fn detail(
    result: &CallPathComparison,
    change: &CallPathChange,
    label: &str,
    metric: HotspotSort,
) -> String {
    metric_detail(
        change.counts(metric),
        result.totals(),
        result.delta(change, metric),
        label,
    )
}
