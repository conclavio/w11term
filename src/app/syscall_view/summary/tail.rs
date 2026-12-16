//! Inspect individual measured events without changing the grouped trace view.
use super::*;
use std::sync::Weak;

pub enum Action {
    Open(Weak<Summary>, usize),
    Ready(Arc<()>, Option<Calls>),
    Page(Arc<()>, bool),
    Select(Arc<()>, usize),
}

pub struct Calls {
    title: String,
    indices: Vec<usize>,
    page: usize,
    selected: usize,
    // List selection changes can arrive after switching pages or reopening.
    revision: Arc<()>,
}

fn event(tab: TabId, action: Action) -> Message {
    message(super::Action::Calls(tab, action))
}

impl ViewState {
    pub(super) fn selection(&self) -> Option<(&Arc<Summary>, usize)> {
        let ranked = self.ranked.as_ref()?;
        let row = *ranked.order.get(self.page * ROWS + self.selected)?;
        Some((&ranked.summary, row))
    }

    pub(super) fn calls_button(
        &self,
        tab: TabId,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some((summary, row)) = self.selection() else {
            return View::empty();
        };
        let owner = Arc::downgrade(summary);
        Button::new()
            .grid_row(1)
            .is_enabled(idle)
            .on_click(ctx.callback(move |_| event(tab, Action::Open(owner.clone(), row))))
            .content("Calls at or above p95")
    }
}

impl TerminalApp {
    pub(super) fn timing_calls(
        &mut self,
        tab: TabId,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Open(owner, row) => {
                let Some(page) = self.summary_input(tab) else {
                    return;
                };
                let Some((summary, selected)) = page.timing.selection() else {
                    return;
                };
                if selected != row || !owner.ptr_eq(&Arc::downgrade(summary)) {
                    return;
                }
                let Some(trace) = page.loaded.clone() else {
                    return;
                };
                let summary = summary.clone();
                let ticket = page.begin("Finding calls at or above p95…");
                let rejected = event(tab, Action::Ready(ticket.clone(), None));
                ctx.spawn_background_with_rejection(
                    move |_| {
                        let calls = Calls::new(&trace, &summary, row);
                        event(tab, Action::Ready(ticket, calls))
                    },
                    rejected,
                );
            }
            Action::Ready(ticket, calls) => {
                if let Some(page) = self.syscall_page(tab)
                    && page.finish(&ticket)
                    && page.timing.open
                {
                    if calls.is_none() {
                        page.status = Some("Could not load the recorded p95 calls.".into());
                    }
                    page.timing.tail = calls;
                }
            }
            Action::Select(revision, index) => {
                if let Some(calls) = self.active_calls(tab, &revision)
                    && index < calls.rows().len()
                {
                    calls.selected = index;
                }
            }
            Action::Page(revision, next) => {
                if let Some(calls) = self.active_calls(tab, &revision) {
                    let page = step(calls.page, calls.indices.len().div_ceil(ROWS), next);
                    if page != calls.page {
                        calls.page = page;
                        calls.selected = 0;
                        calls.revision = Arc::new(());
                    }
                }
            }
        }
    }

    fn active_calls(&mut self, tab: TabId, revision: &Arc<()>) -> Option<&mut Calls> {
        self.syscall_page(tab)
            .filter(|page| page.pending.is_none() && page.timing.open)?
            .timing
            .tail
            .as_mut()
            .filter(|calls| Arc::ptr_eq(&calls.revision, revision))
    }
}

impl Calls {
    fn new(trace: &Trace, summary: &Summary, row: usize) -> Option<Self> {
        let stat = summary.rows.get(row)?;
        let time = stat.timing.as_ref()?;
        let indices = trace.calls_at_or_above_p95(summary, row);
        if indices.is_empty() {
            return None;
        }
        let scope = summary
            .pid
            .map_or_else(|| "All processes".into(), |pid| format!("PID {pid}"));
        let title = format!(
            "{} · {scope} · {} of {} timed calls at or above p95 · {} ms",
            stat.syscall,
            indices.len(),
            time.calls,
            millis(u128::from(time.p95_duration_ns))
        );
        Some(Self {
            title,
            indices,
            page: 0,
            selected: 0,
            revision: Arc::new(()),
        })
    }

    fn rows(&self) -> &[usize] {
        let start = self.page * ROWS;
        &self.indices[start..(start + ROWS).min(self.indices.len())]
    }

    pub(super) fn view(
        &self,
        tab: TabId,
        trace: &Trace,
        mut header: Vec<KeyedView>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let rows = self.rows();
        let pages = self.indices.len().div_ceil(ROWS);
        header.push(KeyedView::new(
            "p95-counts",
            TextBlock::new()
                .text(&self.title)
                .text_wrapping(TextWrapping::Wrap),
        ));
        if pages > 1 {
            let go = |next| {
                let revision = self.revision.clone();
                ctx.callback(move |_| event(tab, Action::Page(revision.clone(), next)))
            };
            header.push(KeyedView::new(
                "p95-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        navigation(
                            "p95 page",
                            self.page > 0,
                            self.page + 1 < pages,
                            go(false),
                            go(true),
                        ),
                        TextBlock::new()
                            .vertical_alignment(VerticalAlignment::Center)
                            .text(format!("Page {} of {pages}", self.page + 1)),
                    )),
            ));
        }
        let mut original = String::new();
        for raw in trace.events()[rows[self.selected]].originals() {
            append_raw(&mut original, trace, raw);
        }
        let revision = self.revision.clone();
        let list = ListView::new()
            .automation_name("Calls at or above the 95th percentile")
            .selected_index(self.selected)
            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                index.map_or(Message::ControlIdle, |index| {
                    event(tab, Action::Select(revision.clone(), index))
                })
            }))
            .collection_slot(
                ListViewSlot::Items,
                rows.iter().enumerate().map(|(i, &index)| {
                    let call = &trace.events()[index];
                    let pid = call
                        .pid
                        .map_or_else(|| "PID unknown".into(), |pid| format!("PID {pid}"));
                    let status = call.error.as_deref().unwrap_or(call.outcome.label());
                    let duration = millis(u128::from(
                        call.duration.expect("p95 includes timed calls only"),
                    ));
                    let mut label = format!(
                        "{} · {pid} · {duration} ms · {status}",
                        self.page * ROWS + i + 1
                    );
                    if let Some(at) = trace.relative_start(index) {
                        let _ = write!(label, " · +{} ms", millis(u128::from(at)));
                    }
                    if !call.resource.is_empty() {
                        let name: String = call.resource.chars().take(150).collect();
                        let _ = write!(label, " · {}", safe_text(&name));
                    }
                    KeyedView::new(
                        index,
                        ListViewItem::new().automation_name(&label).content(
                            TextBlock::new()
                                .text(label)
                                .text_wrapping(TextWrapping::Wrap),
                        ),
                    )
                }),
            );
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .margin(12.0)
            .row_spacing(12.0)
            .children((
                StackPanel::new().spacing(8.0).keyed_children(header),
                Grid::new()
                    .grid_row(1)
                    .columns([GridLength::STAR, GridLength::STAR])
                    .column_spacing(16.0)
                    .children((
                        list,
                        ScrollViewer::new().grid_column(1).content(
                            TextBlock::new()
                                .automation_id("syscall-p95-original-text")
                                .is_text_selection_enabled(true)
                                .text_wrapping(TextWrapping::Wrap)
                                .text(original),
                        ),
                    )),
            ))
    }
}
