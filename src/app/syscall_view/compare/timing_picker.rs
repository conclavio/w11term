use super::*;

const PAGE_SIZE: usize = 24;
const MAX_MATCHES: usize = 240;

pub enum Action {
    Open(TabId),
    Back(TabId),
    Query(TabId, String),
    Search(TabId),
    Ready(TabId, Arc<()>, Result<Matches, &'static str>),
    Page(TabId, bool),
    Select(TabId, ComparisonTimingAnchor),
    Use(TabId),
}

pub struct Matches {
    query: String,
    anchors: Vec<ComparisonTimingAnchor>,
    limited: bool,
}

#[derive(Default)]
pub(super) struct ViewState {
    pub(super) open: bool,
    query: String,
    matches: Option<Matches>,
    page: usize,
    selected: Option<ComparisonTimingAnchor>,
}

fn event(action: Action) -> Message {
    message(super::Action::TimingPicker(action))
}

impl TerminalApp {
    pub(super) fn syscall_timing_picker_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Open(tab) => {
                if self.tabs.active_id() == Some(tab)
                    && let Some(state) = self.comparison_input(tab)
                {
                    state.timing_picker.open = true;
                    if state.timing_picker.matches.is_none() {
                        self.search_timing_picker(tab, ctx);
                    }
                }
            }
            Action::Back(tab) => {
                if let Some(page) = self.timing_picker_input(tab) {
                    page.comparison.timing_picker.open = false;
                    page.status = None;
                }
            }
            Action::Query(tab, input) => {
                if let Some(page) = self.timing_picker_input(tab) {
                    page.comparison.timing_picker.query =
                        input.chars().take(trace::MAX_QUERY_CHARS).collect();
                }
            }
            Action::Search(tab) => self.search_timing_picker(tab, ctx),
            Action::Ready(tab, ticket, result) => {
                if let Some(page) = self.syscall_page(tab)
                    && page.finish(&ticket)
                    && page.comparison.timing_picker.open
                {
                    match result {
                        Ok(matches) => {
                            let picker = &mut page.comparison.timing_picker;
                            picker.selected = matches.anchors.first().copied();
                            picker.page = 0;
                            picker.matches = Some(matches);
                        }
                        Err(error) => page.status = Some(error.into()),
                    }
                }
            }
            Action::Page(tab, next) => {
                if let Some(page) = self.timing_picker_input(tab) {
                    let picker = &mut page.comparison.timing_picker;
                    let page = step(picker.page, picker.pages(), next);
                    if picker.page != page {
                        picker.page = page;
                        picker.selected = picker.page_anchors().first().copied();
                    }
                }
            }
            Action::Select(tab, anchor) => {
                if let Some(page) = self.timing_picker_input(tab)
                    && page
                        .comparison
                        .timing_picker
                        .page_anchors()
                        .contains(&anchor)
                {
                    page.comparison.timing_picker.selected = Some(anchor);
                }
            }
            Action::Use(tab) => {
                if let Some(page) = self.timing_picker_input(tab)
                    && let Some(anchor) = page.comparison.timing_picker.selection()
                {
                    page.comparison.timing_picker.open = false;
                    self.filter_trace_comparison(tab, FilterEdit::Anchor(Some(anchor)), ctx);
                }
            }
        }
    }

    fn timing_picker_input(&mut self, tab: TabId) -> Option<&mut PageState> {
        if self.tabs.active_id() != Some(tab) {
            return None;
        }
        self.syscall_page(tab).filter(|page| {
            page.comparison.open && page.comparison.timing_picker.open && page.pending.is_none()
        })
    }

    fn search_timing_picker(&mut self, tab: TabId, ctx: &ComponentContext<Self>) {
        let Some(page) = self.timing_picker_input(tab) else {
            return;
        };
        let Some(compare) = page.comparison.compare.clone() else {
            return;
        };
        let query = page.comparison.timing_picker.query.trim().to_owned();
        let ticket = page.begin("Finding aligned calls with usable times…");
        let rejected = event(Action::Ready(
            tab,
            ticket.clone(),
            Err("Timing reference search worker unavailable"),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Err("Timing reference search was cancelled")
                } else {
                    let mut anchors = compare.search_timing_anchors(&query, MAX_MATCHES + 1);
                    let limited = anchors.len() > MAX_MATCHES;
                    anchors.truncate(MAX_MATCHES);
                    Ok(Matches {
                        query,
                        anchors,
                        limited,
                    })
                };
                event(Action::Ready(tab, ticket, result))
            },
            rejected,
        );
    }
}

impl ViewState {
    fn current_matches(&self) -> Option<&Matches> {
        self.matches
            .as_ref()
            .filter(|matches| matches.query == self.query.trim())
    }

    fn pages(&self) -> usize {
        self.current_matches().map_or(1, |matches| {
            matches.anchors.len().div_ceil(PAGE_SIZE).max(1)
        })
    }

    fn page_anchors(&self) -> &[ComparisonTimingAnchor] {
        let Some(matches) = self.current_matches() else {
            return &[];
        };
        let start = self.page * PAGE_SIZE;
        &matches.anchors[start..(start + PAGE_SIZE).min(matches.anchors.len())]
    }

    fn selection(&self) -> Option<ComparisonTimingAnchor> {
        self.selected
            .filter(|anchor| self.page_anchors().contains(anchor))
    }

    pub(super) fn view(
        &self,
        tab: TabId,
        compare: &Comparison,
        mut header: Vec<KeyedView>,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        header.push(KeyedView::new(
            "timing-reference-actions",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    Button::new()
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| event(Action::Back(tab))))
                        .content("Back to syscall comparison"),
                    Button::new()
                        .is_enabled(idle && self.selection().is_some())
                        .on_click(ctx.callback(move |_| event(Action::Use(tab))))
                        .content("Use timing reference"),
                )),
        ));
        header.push(KeyedView::new(
            "timing-reference-query",
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .column_spacing(8.0)
                .children((
                    TextBox::new()
                        .automation_name("Find aligned syscall pairs")
                        .placeholder_text("Syscall, resource, or source file:line")
                        .is_enabled(idle)
                        .text(&self.query)
                        .on_text_changed(
                            ctx.callback(move |input| event(Action::Query(tab, input))),
                        ),
                    Button::new()
                        .grid_column(1)
                        .is_enabled(idle && self.current_matches().is_none())
                        .on_click(ctx.callback(move |_| event(Action::Search(tab))))
                        .content("Search timing references"),
                )),
        ));
        if compare.limited_for(false) {
            header.push(KeyedView::new(
                "timing-reference-limit",
                TextBlock::new()
                    .text("The comparison reached its limit. Some aligned calls may be missing.")
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        if let Some(matches) = self.current_matches() {
            let count = matches.anchors.len();
            let pages = self.pages();
            let label = if count == 0 {
                "No reliably aligned pairs with usable times match.".to_owned()
            } else if matches.limited {
                format!(
                    "Showing the first {count} matching pairs · Page {} of {pages}. Refine the search to find later calls.",
                    self.page + 1
                )
            } else {
                format!(
                    "{count} matching {} · Page {} of {pages}",
                    if count == 1 { "pair" } else { "pairs" },
                    self.page + 1
                )
            };
            header.push(KeyedView::new(
                "timing-reference-results",
                TextBlock::new()
                    .text(label)
                    .text_wrapping(TextWrapping::Wrap),
            ));
            if pages > 1 {
                header.push(KeyedView::new(
                    "timing-reference-pages",
                    navigation(
                        "timing reference page",
                        idle && self.page > 0,
                        idle && self.page + 1 < pages,
                        ctx.callback(move |_| event(Action::Page(tab, false))),
                        ctx.callback(move |_| event(Action::Page(tab, true))),
                    ),
                ));
            }
        }

        let anchors: Arc<[ComparisonTimingAnchor]> = self.page_anchors().into();
        let selected = anchors
            .iter()
            .position(|&anchor| Some(anchor) == self.selected);
        let selection_anchors = anchors.clone();
        Grid::new()
            .rows([GridLength::Auto, GridLength::Star(1.0)])
            .row_spacing(8.0)
            .margin(12.0)
            .children((
                StackPanel::new().spacing(8.0).keyed_children(header),
                ListView::new()
                    .grid_row(1)
                    .automation_name("Timing reference pairs")
                    .selected_index(selected)
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index
                            .and_then(|index| selection_anchors.get(index))
                            .map_or(Message::ControlIdle, |&anchor| {
                                event(Action::Select(tab, anchor))
                            })
                    }))
                    .collection_slot(
                        ListViewSlot::Items,
                        anchors.iter().map(|&anchor| item(compare, anchor)),
                    ),
            ))
    }
}

fn item(comparison: &Comparison, anchor: ComparisonTimingAnchor) -> KeyedView {
    let calls = [0, 1].map(|side| &comparison.traces()[side].events()[anchor.event(side)]);
    let resource: String = calls[0].resource.chars().take(126).collect();
    let call = format!("{} · {}", safe_text(&calls[0].name), safe_text(&resource));
    let sources = calls.map(|call| {
        let source = call
            .originals()
            .next()
            .expect("a syscall has a source record");
        format!("{}:{}", source.source_number(), source.line)
    });
    let locations = format!("Working {} · Failing {}", sources[0], sources[1]);
    let label = format!("{call} · {locations}");
    KeyedView::new(
        anchor.event(0).to_string(),
        ListViewItem::new().automation_name(label).content(
            StackPanel::new().children((
                TextBlock::new()
                    .text(call)
                    .text_wrapping(TextWrapping::Wrap),
                TextBlock::new().text(locations),
            )),
        ),
    )
}
