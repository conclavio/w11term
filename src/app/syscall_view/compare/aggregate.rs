use super::*;
use crate::app::syscall_view::summary::{distribution, millis, summary_scope};
use trace::{SummaryChange, SummaryComparison, SummarySort};

mod errnos;

const PAGE_SIZE: usize = 32;
const SIDES: [&str; 2] = ["Working", "Failing"];

pub enum Action {
    Open(TabId),
    Back(TabId),
    Pid(TabId, usize, String),
    Query(TabId, String),
    Apply(TabId),
    Sort(TabId, usize),
    Ready(TabId, Arc<()>, Result<Arc<SummaryComparison>, String>),
    Page(TabId, bool),
    Select(TabId, Arc<SummaryComparison>, usize),
    ErrnoPage(TabId, bool),
    ErrnoSelect {
        tab: TabId,
        revision: u64,
        syscall: usize,
        page: usize,
        index: usize,
    },
    Jump(TabId, usize, EvidenceKind),
    Export(TabId),
}

pub enum EvidenceKind {
    Slowest,
    FirstError,
}

#[derive(Default)]
pub(super) struct ViewState {
    pub(super) open: bool,
    pids: [String; 2],
    filter: String,
    result: Option<Arc<SummaryComparison>>,
    page: usize,
    selected: usize,
    selected_errno: usize,
    revision: u64,
}

fn event(action: Action) -> Message {
    message(super::Action::Aggregate(action))
}

impl TerminalApp {
    pub(super) fn syscall_aggregate_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Open(tab) => {
                if let Some(page) = self.syscall_page(tab).filter(|page| {
                    page.comparison.open
                        && !page.comparison.aggregate.open
                        && page.pending.is_none()
                }) {
                    page.comparison.aggregate.open = true;
                    if page.comparison.aggregate.result.is_none() {
                        self.rank_summary_comparison(
                            tab,
                            [None; 2],
                            SummarySort::Total,
                            String::new(),
                            ctx,
                        );
                    }
                }
            }
            Action::Back(tab) => {
                if let Some(page) = self.aggregate_input(tab) {
                    page.comparison.aggregate.open = false;
                    page.status = None;
                }
            }
            Action::Pid(tab, side, input) => {
                if let Some(page) = self.aggregate_input(tab)
                    && let Some(pid) = page.comparison.aggregate.pids.get_mut(side)
                {
                    *pid = input.chars().take(32).collect();
                }
            }
            Action::Query(tab, input) => {
                if let Some(page) = self.aggregate_input(tab) {
                    page.comparison.aggregate.filter =
                        input.chars().take(trace::MAX_QUERY_CHARS).collect();
                }
            }
            Action::Apply(tab) => {
                let Some(page) = self.aggregate_input(tab) else {
                    return;
                };
                let state = &page.comparison.aggregate;
                let mut pids = [None; 2];
                for (side, raw) in state.pids.iter().enumerate() {
                    let input = raw.trim();
                    if input.is_empty() {
                        continue;
                    }
                    let Some(pid) = input.parse::<u32>().ok().filter(|&pid| pid != 0) else {
                        page.status = Some(format!(
                            "Enter a positive {} {} or leave it blank.",
                            SIDES[side],
                            state.id_label(side)
                        ));
                        return;
                    };
                    pids[side] = Some(pid);
                }
                let sort = state
                    .result
                    .as_ref()
                    .map_or(SummarySort::Total, |result| result.sort());
                let filter = state.filter.clone();
                self.rank_summary_comparison(tab, pids, sort, filter, ctx);
            }
            Action::Sort(tab, index) => {
                if let Some((_, _, sort)) = SummarySort::CHOICES.get(index)
                    && let Some(page) = self.aggregate_input(tab)
                    && let Some(result) = &page.comparison.aggregate.result
                    && result.sort() != *sort
                {
                    let pids = result.pids();
                    let filter = result.filter().to_owned();
                    self.rank_summary_comparison(tab, pids, *sort, filter, ctx);
                }
            }
            Action::Ready(tab, ticket, result) => {
                if let Some(page) = self.syscall_page(tab)
                    && page.finish(&ticket)
                    && page.comparison.aggregate.open
                {
                    match result {
                        Ok(result) => page.comparison.aggregate.set_result(result),
                        Err(error) => page.status = Some(error),
                    }
                }
            }
            Action::Page(tab, next) => {
                if let Some(page) = self.aggregate_input(tab) {
                    let state = &mut page.comparison.aggregate;
                    let page = step(state.page, state.pages(), next);
                    if page != state.page {
                        state.page = page;
                        state.selected = page * PAGE_SIZE;
                        state.selected_errno = 0;
                    }
                }
            }
            Action::Select(tab, snapshot, index) => {
                if let Some(page) = self.aggregate_input(tab) {
                    let state = &mut page.comparison.aggregate;
                    if state
                        .result
                        .as_ref()
                        .is_some_and(|active| Arc::ptr_eq(active, &snapshot))
                        && state.page_rows().contains(&index)
                        && state.selected != index
                    {
                        state.selected = index;
                        state.selected_errno = 0;
                    }
                }
            }
            Action::ErrnoPage(tab, next) => {
                if let Some(page) = self.aggregate_input(tab) {
                    page.comparison.aggregate.page_errnos(next);
                }
            }
            Action::ErrnoSelect {
                tab,
                revision,
                syscall,
                page: errno_page,
                index,
            } => {
                if let Some(page) = self.aggregate_input(tab) {
                    page.comparison
                        .aggregate
                        .select_errno(revision, syscall, errno_page, index);
                }
            }
            Action::Jump(tab, side, kind) => {
                if self.tabs.active_id() == Some(tab)
                    && let Some(page) = self.aggregate_input(tab)
                    && let state = &page.comparison.aggregate
                    && let Some(result) = &state.result
                    && let Some(index) = state.evidence_event(result, side, kind)
                {
                    let mut evidence = Box::<PageState>::default();
                    if evidence
                        .load_evidence(result.source(side).0.clone(), index)
                        .is_some()
                    {
                        self.new_syscall_viewer(evidence, ctx);
                    }
                }
            }
            Action::Export(tab) => {
                if self.tabs.active_id() == Some(tab)
                    && let Some(result) = self
                        .aggregate_input(tab)
                        .and_then(|page| page.comparison.aggregate.result.clone())
                {
                    self.begin_text_export(
                        text_export::Subject::SyscallSummaryComparison,
                        move |file| result.write_json(file),
                        ctx,
                    );
                }
            }
        }
    }

    fn aggregate_input(&mut self, tab: TabId) -> Option<&mut PageState> {
        self.syscall_page(tab).filter(|page| {
            page.comparison.open && page.comparison.aggregate.open && page.pending.is_none()
        })
    }

    fn rank_summary_comparison(
        &mut self,
        tab: TabId,
        pids: [Option<u32>; 2],
        sort: SummarySort,
        filter: String,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(page) = self.aggregate_input(tab) else {
            return;
        };
        let Some(compare) = &page.comparison.compare else {
            return;
        };
        let traces = compare.traces().clone();
        let prior = page.comparison.aggregate.result.clone();
        let ticket = page.begin("Comparing syscall summaries…");
        let rejected = event(Action::Ready(
            tab,
            ticket.clone(),
            Err("Syscall summary worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Err("Comparing syscall summaries was cancelled".into())
                } else {
                    prior
                        .as_ref()
                        .map_or_else(
                            || SummaryComparison::new(traces, pids, sort, &filter),
                            |prior| prior.update(pids, sort, &filter),
                        )
                        .map(Arc::new)
                        .map_err(|error| format!("{error:#}"))
                };
                event(Action::Ready(tab, ticket, result))
            },
            rejected,
        );
    }
}

impl ViewState {
    fn id_label(&self, side: usize) -> &'static str {
        if self
            .result
            .as_ref()
            .is_some_and(|result| result.source(side).0.captured_thread().is_some())
        {
            "TID"
        } else {
            "PID"
        }
    }

    fn set_result(&mut self, result: Arc<SummaryComparison>) {
        let current = self
            .result
            .as_ref()
            .and_then(|result| result.rows().get(self.selected));
        self.selected = current
            .and_then(|row| {
                result
                    .rows()
                    .iter()
                    .position(|candidate| candidate.syscall == row.syscall)
            })
            .unwrap_or_default();
        self.page = self.selected / PAGE_SIZE;
        self.selected_errno = 0;
        self.result = Some(result);
        self.revision = self.revision.wrapping_add(1);
    }

    fn pages(&self) -> usize {
        self.result
            .as_ref()
            .map_or(1, |result| result.rows().len().div_ceil(PAGE_SIZE).max(1))
    }

    fn page_rows(&self) -> std::ops::Range<usize> {
        let start = self.page * PAGE_SIZE;
        let count = self.result.as_ref().map_or(0, |result| result.rows().len());
        start..(start + PAGE_SIZE).min(count)
    }

    fn evidence_event(
        &self,
        result: &SummaryComparison,
        side: usize,
        kind: EvidenceKind,
    ) -> Option<usize> {
        match kind {
            EvidenceKind::Slowest => {
                let timing = result.stats(self.selected, side)?.timing.as_ref()?;
                Some(timing.slowest_event)
            }
            EvidenceKind::FirstError => {
                let errno = result
                    .rows()
                    .get(self.selected)?
                    .errnos()
                    .get(self.selected_errno)?;
                Some(errno.sides[side]?.first_event)
            }
        }
    }

    pub(super) fn view(
        &self,
        tab: TabId,
        mut header: Vec<KeyedView>,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let sort = self
            .result
            .as_ref()
            .map_or(SummarySort::Total, |result| result.sort());
        let pid_field = |side| {
            let id = self.id_label(side);
            TextBox::new()
                .grid_column(side as i32)
                .automation_name(format!("{} summary {id}", SIDES[side]))
                .placeholder_text(format!("{} {id} (all if blank)", SIDES[side]))
                .is_enabled(idle)
                .text(&self.pids[side])
                .on_text_changed(ctx.callback(move |input| event(Action::Pid(tab, side, input))))
        };
        header.extend([
            KeyedView::new(
                "summary-actions",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .is_enabled(idle)
                            .on_click(ctx.callback(move |_| event(Action::Back(tab))))
                            .content("Back to call comparison"),
                        Button::new()
                            .is_enabled(idle && self.result.is_some())
                            .on_click(ctx.callback(move |_| event(Action::Export(tab))))
                            .content("Export summary comparison…"),
                    )),
            ),
            KeyedView::new(
                "summary-scope",
                Grid::new()
                    .columns([
                        GridLength::Star(1.0),
                        GridLength::Star(1.0),
                        GridLength::Star(1.2),
                        GridLength::Auto,
                    ])
                    .column_spacing(6.0)
                    .children((
                        pid_field(0),
                        pid_field(1),
                        TextBox::new()
                            .grid_column(2)
                            .automation_name("Filter syscall summary comparison")
                            .placeholder_text("Filter syscall names")
                            .is_enabled(idle)
                            .text(&self.filter)
                            .on_text_changed(
                                ctx.callback(move |input| event(Action::Query(tab, input))),
                            ),
                        Button::new()
                            .grid_column(3)
                            .is_enabled(idle)
                            .on_click(ctx.callback(move |_| event(Action::Apply(tab))))
                            .content("Apply summary filters"),
                    )),
            ),
        ]);
        let Some(result) = &self.result else {
            return StackPanel::new()
                .spacing(8.0)
                .margin(12.0)
                .keyed_children(header);
        };
        let sort_index = SummarySort::CHOICES
            .iter()
            .position(|(_, _, choice)| *choice == sort)
            .unwrap_or_default();
        header.push(KeyedView::new(
            "summary-ranking",
            ComboBox::new()
                .automation_name("Syscall summary comparison sort")
                .items_source(SummarySort::CHOICES.map(|(_, _, choice)| match choice {
                    SummarySort::Total => "Change in total duration",
                    SummarySort::Slowest => "Change in slowest call",
                    SummarySort::Calls => "Change in call count",
                    SummarySort::Errors => "Change in error count",
                    SummarySort::P95 => "Change in 95th percentile",
                }))
                .selected_index(sort_index)
                .is_enabled(idle)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        event(Action::Sort(tab, index))
                    })
                })),
        ));
        for (side, label) in SIDES.into_iter().enumerate() {
            let (trace, scope) = result.source(side);
            let pid = summary_scope(trace, scope);
            let file = trace
                .first_path()
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            header.push(line(
                label,
                format!(
                    "{label} · {file} · {pid} · {} calls · {} timed",
                    scope.calls, scope.timed_calls
                ),
            ));
        }
        let count = result.rows().len();
        let pages = self.pages();
        let mut list_header = vec![line(
            "summary-count",
            format!(
                "{} {} · Page {} of {pages}",
                count,
                if count == 1 { "syscall" } else { "syscalls" },
                self.page + 1
            ),
        )];
        if pages > 1 {
            let page_button = |label, next, enabled| {
                Button::new()
                    .is_enabled(idle && enabled)
                    .on_click(ctx.callback(move |_| event(Action::Page(tab, next))))
                    .content(label)
            };
            list_header.push(KeyedView::new(
                "summary-page",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        page_button("Previous page", false, self.page > 0),
                        page_button("Next page", true, self.page + 1 < pages),
                    )),
            ));
        }

        let rows = self.page_rows();
        let first = rows.start;
        let selected = rows.contains(&self.selected).then(|| self.selected - first);
        let snapshot = result.clone();
        let list = Grid::new()
            .rows([GridLength::Auto, GridLength::Star(1.0)])
            .row_spacing(6.0)
            .keyed_children([
                KeyedView::new(
                    "summary-list-header",
                    StackPanel::new().spacing(4.0).keyed_children(list_header),
                ),
                KeyedView::new(
                    format!("summary-list-{}-{}", self.revision, self.page),
                    ListView::new()
                        .grid_row(1)
                        .automation_name("Syscall summary comparison rows")
                        .selected_index(selected)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index.map_or(Message::ControlIdle, |index| {
                                event(Action::Select(tab, snapshot.clone(), first + index))
                            })
                        }))
                        .collection_slot(
                            ListViewSlot::Items,
                            rows.map(|index| {
                                let row = &result.rows()[index];
                                let label =
                                    format!("{} · {}", row.syscall, ranked_delta(row, sort));
                                KeyedView::new(
                                    row.syscall.to_string(),
                                    ListViewItem::new().automation_name(&label).content(
                                        TextBlock::new()
                                            .text(label)
                                            .text_trimming(TextTrimming::CharacterEllipsis),
                                    ),
                                )
                            }),
                        ),
                ),
            ]);
        Grid::new()
            .rows([GridLength::Auto, GridLength::Star(1.0)])
            .margin(12.0)
            .row_spacing(12.0)
            .children((
                StackPanel::new().spacing(6.0).keyed_children(header),
                Grid::new()
                    .grid_row(1)
                    .columns([GridLength::Star(1.0), GridLength::Star(1.3)])
                    .column_spacing(12.0)
                    .children((list, self.details(tab, result, idle, ctx))),
            ))
    }

    fn details(
        &self,
        tab: TabId,
        result: &SummaryComparison,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some(row) = result.rows().get(self.selected) else {
            return TextBlock::new()
                .grid_column(1)
                .text("No observed syscalls match the summary filters.")
                .into();
        };
        let counts = row.counts();
        let timing = row.timing();
        let mut fields = vec![
            line("syscall", row.syscall.to_string()),
            line(
                "counts",
                format!(
                    "Call delta {:+} · Error delta {:+} · Incomplete call delta {:+}",
                    counts.call_delta, counts.error_delta, counts.incomplete_call_delta
                ),
            ),
            line(
                "total",
                format!("Total duration delta {}", signed_millis(timing.total_ns)),
            ),
            line(
                "max",
                format!("Slowest call delta {}", signed_millis(timing.max_ns)),
            ),
            line("p95", format!("p95 delta {}", signed_millis(timing.p95_ns))),
        ];
        fields.extend(self.errno_details(tab, row.errnos(), idle, ctx));
        for (side, label) in SIDES.into_iter().enumerate() {
            let stats = result.stats(self.selected, side);
            let clock = stats.and_then(|stats| stats.timing.as_ref());
            let detail = stats.map_or_else(
                || format!("{label} · No recorded calls"),
                |stats| {
                    format!(
                        "{label} · {} calls · {} timed · {} errors · {} incomplete",
                        stats.calls,
                        clock.map_or(0, |time| time.calls),
                        stats.errors,
                        stats.incomplete_calls
                    )
                },
            );
            fields.push(line(label, detail));
            if let Some(clock) = clock {
                fields.push(line(
                    format!("timing-{side}"),
                    format!(
                        "{label} · {} ms recorded · {} ms slowest",
                        millis(clock.total_ns),
                        millis(u128::from(clock.max_ns))
                    ),
                ));
                fields.push(line(
                    format!("distribution-{side}"),
                    format!("{label} · {}", distribution(clock)),
                ));
                fields.push(KeyedView::new(
                    format!("jump-{side}"),
                    Button::new()
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| {
                            event(Action::Jump(tab, side, EvidenceKind::Slowest))
                        }))
                        .content(if side == 0 {
                            "Open working slowest call"
                        } else {
                            "Open failing slowest call"
                        }),
                ));
            }
        }
        ScrollViewer::new()
            .grid_column(1)
            .content(StackPanel::new().spacing(6.0).keyed_children(fields))
    }
}

fn line(key: impl Into<String>, content: String) -> KeyedView {
    let key: String = key.into();
    KeyedView::new(
        key,
        TextBlock::new()
            .text(content)
            .text_wrapping(TextWrapping::Wrap),
    )
}

fn ranked_delta(row: &SummaryChange, sort: SummarySort) -> String {
    match sort {
        SummarySort::Total => format!("Total duration {}", signed_millis(row.timing().total_ns)),
        SummarySort::Slowest => format!("Slowest call {}", signed_millis(row.timing().max_ns)),
        SummarySort::P95 => format!("p95 {}", signed_millis(row.timing().p95_ns)),
        SummarySort::Calls => format!("Calls {:+}", row.counts().call_delta),
        SummarySort::Errors => format!("Errors {:+}", row.counts().error_delta),
    }
}

fn signed_millis(value: Option<i128>) -> String {
    value.map_or_else(
        || "unavailable".into(),
        |value| {
            let sign = if value < 0 { '-' } else { '+' };
            format!("{sign}{} ms", millis(value.unsigned_abs()))
        },
    )
}
