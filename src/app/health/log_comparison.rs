use super::*;
use crate::app::log_text::{self, Query};
use anyhow::Context;
use std::path::PathBuf;
use w11term::{
    diagnostic_history::Kind,
    diagnostic_text::{safe_text, signed_delta},
    sftp::TransferCancel,
    ssh::health::{
        Target,
        log_snapshot::{
            DockerSampleContext, DockerSampleKind, Scope,
            archive::Side,
            comparison::{
                Capture, CaptureRequest, CaptureSource, CaptureWatches, Category, Comparison,
                FirstDifference, FirstTiming, Group, JsonRows, RecordedDockerVerdict, Row, Sort,
                Table,
            },
        },
        saved::{
            docker_usage::{Sort as DockerMetric, format_percent, format_points},
            history::format_sample_time,
        },
    },
};

mod assistance;
mod order;
mod report;
mod source_watch;

pub(super) const TITLE: &str = "SSH log comparison";
const DOCKER_EVENT_TITLE: &str = "Docker event comparison";
const DOCKER_EVENT_RETENTION: &str = "Shows Docker events still retained by the daemon.";
const PAGE_SIZE: usize = 20;
const SWAP: &str = "Swap Before and After logs";

pub enum Action {
    Loaded(Arc<()>, Result<Option<Box<Browser>>, String>),
    Navigate(Arc<()>, Change),
    PageReady(Arc<()>, Arc<()>, Result<PageUpdate, String>),
    OrderReady(Arc<()>, Arc<()>, Result<Box<FirstDifference>, String>),
    Export(Arc<()>, report::Export),
    SaveArchive {
        visit: Arc<()>,
        include_sources: bool,
    },
    ReviewWithOpenRouter(Arc<()>),
    InspectSource(Arc<()>, EntryTarget, usize),
    OpenSourceWatch(Arc<()>, usize),
    SourceWatchReady(
        Arc<()>,
        Arc<()>,
        Result<Option<group_saved::JournalWatch>, String>,
    ),
    ReturnToSource(Origin),
}

#[derive(Clone)]
pub enum Change {
    Category(usize),
    Sort(usize),
    EditFilter(String),
    FilterRegex(bool),
    FilterCase(bool),
    FilterWholeWord(bool),
    Library(saved_searches::Action),
    GroupingExpanded(bool),
    OrderExpanded(bool),
    EditGrouping(String),
    ApplyGrouping,
    ApplyFilter,
    Page(usize),
    Expand(usize, bool),
    LastOccurrence(usize, bool),
    Swap,
}

pub(super) enum State {
    Loading(Pending),
    Ready(Box<Browser>),
    Failed(String),
}

enum Source {
    Snapshots([PathBuf; 2]),
    Archive(PathBuf),
    Live {
        requests: Box<[CaptureRequest; 2]>,
        watches: Option<CaptureWatches>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    HealthPeaks,
    Triage { borrowed_health: bool },
    WatchRounds,
    SingleWatch,
    ServiceRuns,
    DockerSamples,
    DockerEventSamples,
    DockerPeakLogs,
    DockerPeakEvents,
}

impl Origin {
    fn back_label(self) -> &'static str {
        match self {
            Self::HealthPeaks => "Back to history comparison",
            Self::Triage { .. } => "Back to Linux triage",
            Self::WatchRounds => "Back to watch host history",
            Self::SingleWatch => "Back to watch round",
            Self::ServiceRuns => "Back to service runs",
            Self::DockerSamples | Self::DockerEventSamples => "Back to trend comparison",
            Self::DockerPeakLogs | Self::DockerPeakEvents => "Back to regression verdict",
        }
    }

    fn loading(self) -> &'static str {
        match self {
            Self::HealthPeaks => "Capturing journals around SSH Health peaks…",
            Self::Triage { .. } => "Comparing journals for both triage readings…",
            Self::WatchRounds | Self::SingleWatch => {
                "Capturing journals around the selected watch rounds…"
            }
            Self::ServiceRuns => "Capturing the selected service run journals…",
            Self::DockerSamples => "Capturing logs around the selected Docker samples…",
            Self::DockerEventSamples => "Capturing Docker events around the selected samples…",
            Self::DockerPeakLogs => "Capturing logs around the observed Docker peaks…",
            Self::DockerPeakEvents => "Capturing Docker events around the observed peaks…",
        }
    }
}

pub(super) struct Pending {
    ticket: Arc<()>,
    cancel: TransferCancel,
    _capture_cancel: Option<[oneshot::Sender<()>; 2]>,
}

impl Pending {
    fn new() -> Self {
        Self {
            ticket: Arc::new(()),
            cancel: TransferCancel::default(),
            _capture_cancel: None,
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl State {
    pub(super) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading(pending) => Some(pending.ticket.clone()),
            _ => None,
        }
    }

    pub(super) fn view(
        &self,
        export_idle: bool,
        origin: Option<Origin>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let docker_events = matches!(
            origin,
            Some(Origin::DockerEventSamples | Origin::DockerPeakEvents)
        ) || matches!(self, Self::Ready(browser) if is_docker_event_comparison(&browser.model));
        let (title, close, swap) = if docker_events {
            (
                DOCKER_EVENT_TITLE,
                "Close Docker event comparison",
                "Swap Before and After events",
            )
        } else {
            (TITLE, "Close SSH log comparison", SWAP)
        };
        let back = origin.map(|origin| {
            (
                origin.back_label(),
                ctx.callback(move |_| message(Action::ReturnToSource(origin))),
            )
        });
        let (body, action) = match self {
            Self::Loading(_) => (
                caption(origin.map_or("Comparing SSH log snapshots…", Origin::loading)).into(),
                None,
            ),
            Self::Failed(error) => (caption(&safe_text(error)).into(), None),
            Self::Ready(browser) => (
                browser.view(export_idle, origin.is_none(), ctx),
                Some(
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .children((
                            saved::comparison_button(
                                swap,
                                "\u{e8ab}",
                                browser.pending.is_none(),
                                browser.callback(Change::Swap, ctx),
                            ),
                            report::button(
                                &browser.visit,
                                export_idle && browser.pending.is_none(),
                                browser.model.can_save_with_source_watches(),
                                ctx,
                            ),
                            saved::comparison_button(
                                "Review comparison with OpenRouter…",
                                "\u{e8f2}",
                                browser.can_review(),
                                {
                                    let visit = Arc::clone(&browser.visit);
                                    ctx.callback(move |_| {
                                        message(Action::ReviewWithOpenRouter(visit.clone()))
                                    })
                                },
                            ),
                        )),
                ),
            ),
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        title,
                        close,
                        ctx.callback(|_| Message::Health(super::Action::Close)),
                        action,
                        back,
                        ctx,
                    )),
                Border::new()
                    .grid_row(1)
                    .padding(Thickness::new(10.0, 0.0, 10.0, 10.0))
                    .content(ScrollViewer::new().content(body)),
            ))
    }
}

#[derive(Clone)]
struct Selection {
    group: Group,
    filter: Query,
    sort: Sort,
    swapped: bool,
}

impl Selection {
    fn table(&self, model: &Comparison, cancel: &TransferCancel) -> anyhow::Result<Arc<Table>> {
        model.view_table(self.group, self.sort, &self.filter, self.swapped, cancel)
    }

    fn sides(&self) -> [usize; 2] {
        if self.swapped { [1, 0] } else { [0, 1] }
    }
}

pub struct PageUpdate {
    model: Arc<Comparison>,
    page: Page,
}

struct Page {
    selection: Selection,
    table: Arc<Table>,
    first: usize,
    rows: Vec<Row>,
}

impl Page {
    fn load(
        selection: Selection,
        model: &Comparison,
        reused: Option<Arc<Table>>,
        first: usize,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Self> {
        let table = match reused {
            Some(table) => table,
            None => selection.table(model, cancel)?,
        };
        let rows = table.page(first, PAGE_SIZE, cancel)?;
        Ok(Self {
            selection,
            table,
            first,
            rows,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Expanded {
    index: usize,
    last: bool,
}

impl Expanded {
    fn lines(self, row: &Row) -> [usize; 2] {
        if self.last {
            row.occurrences.last
        } else {
            row.occurrences.first
        }
    }
}

pub enum EntryTarget {
    Complete,
    Occurrence(Expanded),
    Order(Arc<()>, OrderPoint),
}

#[derive(Clone, Copy)]
pub enum OrderPoint {
    Difference,
    Start(usize),
    End(usize),
}

pub struct Browser {
    pub(super) view_id: u64,
    visit: Arc<()>,
    model: Arc<Comparison>,
    page: Page,
    draft: Query,
    library: saved_searches::LogLibrary,
    grouping_open: bool,
    grouping_draft: String,
    expanded: Option<Expanded>,
    order: Option<order::Check>,
    pending: Option<Pending>,
    error: Option<String>,
}

impl Browser {
    pub(super) fn open_archived_entry(
        path: PathBuf,
        side: Side,
        cancel: &TransferCancel,
    ) -> anyhow::Result<(Box<Self>, inventory::saved_log::Entry)> {
        let visit = Arc::new(());
        let browser = Self::open(visit.clone(), Source::Archive(path), cancel)?;
        let index = match side {
            Side::Before => 0,
            Side::After => 1,
        };
        let entry = browser
            .entry(&visit, EntryTarget::Complete, index)
            .context("Missing the selected SSH log in the comparison")?;
        Ok((browser, entry))
    }

    pub(super) fn renew_visit(&mut self) {
        self.view_id = log_text::next_view_id();
        self.visit = Arc::new(());
        self.library.close();
    }

    fn open(visit: Arc<()>, source: Source, cancel: &TransferCancel) -> anyhow::Result<Box<Self>> {
        let model = Arc::new(match source {
            Source::Snapshots(paths) => Comparison::open(paths, cancel)?,
            Source::Archive(path) => Comparison::open_archive(path, cancel)?,
            Source::Live { requests, watches } => {
                Comparison::capture_live_with_watches(*requests, watches, cancel)?
            }
        });
        let category = Category::ALL
            .into_iter()
            .find(|&category| model.table(category).len != 0);
        let group = category.map_or_else(
            || {
                if model.timing_table().is_some_and(|table| table.len != 0) {
                    Group::Timing
                } else {
                    Group::Category(Category::New)
                }
            },
            Group::Category,
        );
        let selection = Selection {
            group,
            filter: Query::default(),
            sort: Sort::default(),
            swapped: false,
        };
        let page = Page::load(selection, &model, None, 0, cancel)?;
        let grouping_draft = model.grouping.clone().unwrap_or_default();
        Ok(Box::new(Self {
            view_id: log_text::next_view_id(),
            visit,
            model,
            page,
            draft: Query::default(),
            library: saved_searches::LogLibrary::default(),
            grouping_open: false,
            grouping_draft,
            expanded: None,
            order: None,
            pending: None,
            error: None,
        }))
    }

    fn callback(&self, change: Change, ctx: &ViewContext<TerminalApp>) -> Callback<()> {
        let visit = self.visit.clone();
        ctx.callback(move |_| message(Action::Navigate(visit.clone(), change.clone())))
    }

    fn filter_changed(&self) -> bool {
        let applied = &self.page.selection.filter;
        // Preserve literal spacing exactly as it was entered or saved in Find.
        (!self.draft.text.is_empty() || !applied.text.is_empty()) && &self.draft != applied
    }

    fn grouping_text(&self) -> Option<&str> {
        (!self.grouping_draft.is_empty()).then_some(self.grouping_draft.as_str())
    }

    fn grouping_controls(&self, idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let edit = self.visit.clone();
        let expansion = self.visit.clone();
        let applied = self.model.grouping.as_deref();
        let changed = self.grouping_text() != applied;
        let label = if applied.is_some() {
            "Message grouping · On"
        } else {
            "Message grouping"
        };
        let content = if self.grouping_open {
            StackPanel::new().spacing(4.0).children((
                caption("Regex matches are replaced with * before counting."),
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(5.0)
                    .children((
                        TextBox::new()
                            .automation_name("Grouping regex")
                            .automation_id(crate::input::LOG_COMPARISON_GROUPING_TAG)
                            .placeholder_text("Regex to mask")
                            .is_enabled(idle)
                            .text(&self.grouping_draft)
                            .on_text_changed(ctx.callback(move |text| {
                                message(Action::Navigate(edit.clone(), Change::EditGrouping(text)))
                            })),
                        Button::new()
                            .grid_column(1)
                            .automation_name("Apply message grouping")
                            .is_enabled(idle && changed)
                            .on_click(self.callback(Change::ApplyGrouping, ctx))
                            .content("Apply"),
                    )),
                match applied {
                    Some(pattern) if changed => {
                        caption(&format!("Applied regex · {}", safe_text(pattern))).into()
                    }
                    _ => View::empty(),
                },
            ))
        } else {
            View::empty()
        };
        Expander::new()
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .automation_name("Message grouping")
            .is_expanded(self.grouping_open)
            .on_is_expanded_changed(ctx.callback(move |open| {
                message(Action::Navigate(
                    expansion.clone(),
                    Change::GroupingExpanded(open),
                ))
            }))
            .slots([
                SlotView::new(ExpanderSlot::Header, caption(label)),
                SlotView::new(ExpanderSlot::Content, content),
            ])
    }

    fn filter_controls(&self, idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let text_visit = self.visit.clone();
        let ticket = self.visit.clone();
        let library =
            move |action| message(Action::Navigate(ticket.clone(), Change::Library(action)));
        let option =
            |label: &'static str, checked: bool, change: fn(bool) -> Change| {
                let visit = self.visit.clone();
                CheckBox::new()
                    .min_width(0.0)
                    .is_enabled(idle)
                    .is_checked(checked)
                    .on_is_checked_changed(ctx.callback(move |value| {
                        message(Action::Navigate(visit.clone(), change(value)))
                    }))
                    .content(label)
            };
        StackPanel::new().spacing(3.0).children((
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(5.0)
                .children((
                    TextBox::new()
                        .min_width(0.0)
                        .automation_name("Filter log messages")
                        .automation_id(crate::input::LOG_COMPARISON_FILTER_TAG)
                        .placeholder_text("Filter messages")
                        .is_enabled(idle)
                        .text(&self.draft.text)
                        .on_text_changed(ctx.callback(move |text| {
                            message(Action::Navigate(
                                text_visit.clone(),
                                Change::EditFilter(text),
                            ))
                        })),
                    self.library
                        .button(1, ctx, library.clone())
                        .tooltip_with(title_tools::below("Saved searches")),
                    Button::new()
                        .grid_column(2)
                        .automation_name("Apply message filter")
                        .is_enabled(idle && self.filter_changed())
                        .on_click(self.callback(Change::ApplyFilter, ctx))
                        .content("Apply"),
                )),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    option("Regex", self.draft.regex, Change::FilterRegex),
                    option("Match case", self.draft.match_case, Change::FilterCase),
                    option("Whole word", self.draft.whole_word, Change::FilterWholeWord),
                )),
            self.library
                .panel(&self.draft, ctx, library)
                .unwrap_or_else(View::empty),
        ))
    }

    fn view(
        &self,
        export_idle: bool,
        source_watch_available: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let page = &self.page;
        let [before, after] = page.selection.sides();
        let counts = Category::ALL.map(|category| {
            self.model
                .table(if page.selection.swapped {
                    category.swapped()
                } else {
                    category
                })
                .len
        });
        let idle = self.pending.is_none();
        let category_visit = self.visit.clone();
        let sort_visit = self.visit.clone();
        let groups = Group::choices(self.model.timing_table().is_some());
        let verdict = self.model.docker_peak_verdict();
        let [before_role, after_role] = reversed_verdict_roles(verdict.as_ref(), before);
        let card = |side, index: usize, original_role| {
            let capture = &self.model.captures[index];
            let action = if source_watch_available && capture.header.watch_round.is_some() {
                source_watch::button(
                    side,
                    index,
                    &self.visit,
                    self.model.source_watch_file(index).is_some(),
                    idle && export_idle,
                    ctx,
                )
            } else {
                View::empty()
            };
            let visit = self.visit.clone();
            let label = format!("Open complete {side} log");
            let open = title_tools::button(&label)
                .is_enabled(idle)
                .on_click(ctx.callback(move |_| {
                    message(Action::InspectSource(
                        visit.clone(),
                        EntryTarget::Complete,
                        index,
                    ))
                }))
                .content(
                    FontIcon::new()
                        .glyph("\u{e8a5}")
                        .tooltip_with(title_tools::below(&label)),
                );
            capture_card(side, capture, original_role, open, action)
        };
        let mut rows = vec![
            KeyedView::new(
                "docker-verdict",
                verdict.as_ref().map_or_else(View::empty, |verdict| {
                    caption(&docker_verdict_caption(verdict)).into()
                }),
            ),
            KeyedView::new("before", card("Before", before, before_role)),
            KeyedView::new("after", card("After", after, after_role)),
            KeyedView::new(
                "event-retention",
                if is_docker_event_comparison(&self.model) {
                    caption(DOCKER_EVENT_RETENTION).into()
                } else {
                    View::empty()
                },
            ),
            KeyedView::new(
                "totals",
                caption(&format!(
                    "{} new · {} missing · {} frequency changes · {} unchanged",
                    counts[0], counts[1], counts[2], self.model.unchanged
                )),
            ),
            KeyedView::new(
                "timing-totals",
                self.model.timing_table().map_or_else(View::empty, |table| {
                    caption(&format!(
                        "{} first-entry timing changes from the capture starts",
                        table.len
                    ))
                    .into()
                }),
            ),
            KeyedView::new(
                "category",
                ComboBox::new()
                    .automation_name("Log change category")
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .is_enabled(idle)
                    .items_source(groups.iter().map(|group| group.label()))
                    .selected_index(
                        groups
                            .iter()
                            .position(|&group| group == page.selection.group),
                    )
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.map_or(Message::ControlIdle, |index| {
                            message(Action::Navigate(
                                category_visit.clone(),
                                Change::Category(index),
                            ))
                        })
                    })),
            ),
            KeyedView::new(
                "sort",
                Grid::new()
                    .columns([GridLength::Auto, GridLength::Star(1.0)])
                    .column_spacing(8.0)
                    .children((
                        caption("Sort").vertical_alignment(VerticalAlignment::Center),
                        ComboBox::new()
                            .grid_column(1)
                            .min_width(0.0)
                            .automation_name("Log message sort order")
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .is_enabled(idle)
                            .items_source(
                                Sort::ALL.map(|sort| sort.label_for(page.selection.group)),
                            )
                            .selected_index(
                                Sort::ALL
                                    .iter()
                                    .position(|&sort| sort == page.selection.sort),
                            )
                            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                                index.map_or(Message::ControlIdle, |index| {
                                    message(Action::Navigate(
                                        sort_visit.clone(),
                                        Change::Sort(index),
                                    ))
                                })
                            })),
                    )),
            ),
            KeyedView::new("filter", self.filter_controls(idle, ctx)),
            KeyedView::new("grouping", self.grouping_controls(idle, ctx)),
            KeyedView::new("log-order", self.order_view(ctx)),
        ];
        if let Some(path) = self.model.archive_path() {
            rows.insert(
                0,
                KeyedView::new("archive", caption(&safe_text(&path.to_string_lossy()))),
            );
        }
        if let Some(error) = self.model.source_watch_error() {
            rows.push(KeyedView::new(
                "watch-source-error",
                caption(&format!(
                    "Source watches unavailable · {}",
                    safe_text(error)
                )),
            ));
        }
        if !idle && !matches!(self.order, Some(order::Check::Loading)) {
            rows.push(KeyedView::new("busy", caption("Reading log comparison…")));
        }
        if let Some(error) = &self.error {
            rows.push(KeyedView::new("error", caption(&safe_text(error))));
        }
        if idle && self.filter_changed() && !page.selection.filter.text.is_empty() {
            rows.push(KeyedView::new(
                "previous-filter",
                caption("Showing the previous filter results"),
            ));
        }
        if page.rows.is_empty() {
            let none = if !page.selection.filter.text.is_empty() {
                "No changed messages match the filter"
            } else if page.selection.group == Group::All {
                "No changed messages in these snapshots"
            } else {
                "No changes in this category"
            };
            rows.push(KeyedView::new("empty", caption(none)));
        } else {
            let last = page.first + page.rows.len();
            rows.push(KeyedView::new(
                "page",
                StackPanel::new().spacing(4.0).children((
                    caption(&format!(
                        "Messages {}–{} of {}",
                        page.first + 1,
                        last,
                        page.table.len
                    )),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .children((
                            Button::new()
                                .is_enabled(idle && page.first != 0)
                                .on_click(self.callback(
                                    Change::Page(page.first.saturating_sub(PAGE_SIZE)),
                                    ctx,
                                ))
                                .content("Previous page"),
                            Button::new()
                                .is_enabled(idle && last < page.table.len)
                                .on_click(self.callback(Change::Page(last), ctx))
                                .content("Next page"),
                        )),
                )),
            ));
            for (index, row) in page.rows.iter().enumerate() {
                let key = page.first + index;
                rows.push(KeyedView::new(
                    format!("message-{key}"),
                    self.row(key, row, [before, after], ctx),
                ));
            }
        }
        StackPanel::new().spacing(8.0).keyed_children(rows)
    }

    fn row(
        &self,
        index: usize,
        row: &Row,
        [before, after]: [usize; 2],
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let message_text = safe_text(&row.message);
        let trimmed = match message_text.char_indices().nth(180) {
            Some((end, _)) => format!("{}…", &message_text[..end]),
            None if message_text.is_empty() => "(Empty message)".into(),
            None => message_text.clone(),
        };
        let [a, b] = [row.occurrences.count[before], row.occurrences.count[after]];
        let counts = format!(
            "Before {a} · After {b} · Change {}",
            signed_delta(a as u64, b as u64, |n| n.to_string())
        );
        let counts = if self.page.selection.group == Group::All
            && let Some(change) = row.change_label(before == 1)
        {
            format!("{change} · {counts}")
        } else {
            counts
        };
        let expanded = self.expanded.filter(|entry| entry.index == index);
        let visit = self.visit.clone();
        let in_timing_view = self.page.selection.group == Group::Timing;
        let timing = row
            .occurrences
            .first_timing([before, after])
            .map(timing_caption);
        let timing_view = |show: bool| {
            if show && let Some(text) = &timing {
                if expanded.is_some_and(|entry| entry.last) {
                    return caption(&format!("First entry · {text}")).into();
                }
                return caption(text).into();
            }
            View::empty()
        };
        let details = if let Some(target) = expanded {
            let lines = target.lines(row);
            let which = if target.last { "Last" } else { "First" };
            let occurrence = if a > 1 || b > 1 {
                let visit = self.visit.clone();
                CheckBox::new()
                    .min_width(0.0)
                    .is_enabled(self.pending.is_none())
                    .is_checked(target.last)
                    .on_is_checked_changed(ctx.callback(move |last| {
                        message(Action::Navigate(
                            visit.clone(),
                            Change::LastOccurrence(index, last),
                        ))
                    }))
                    .content("Last occurrence")
            } else {
                View::empty()
            };
            let line = |number: usize| {
                if number == 0 {
                    "—".into()
                } else {
                    number.to_string()
                }
            };
            let entry = |side, label, name| -> View {
                if lines[side] == 0 {
                    return View::empty();
                }
                let visit = self.visit.clone();
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name(name)
                    .is_enabled(self.pending.is_none())
                    .on_click(ctx.callback(move |_| {
                        message(Action::InspectSource(
                            visit.clone(),
                            EntryTarget::Occurrence(target),
                            side,
                        ))
                    }))
                    .content(label)
            };
            StackPanel::new().spacing(4.0).children((
                caption(&format!(
                    "{which} entry · Before line {} · After line {}",
                    line(lines[before]),
                    line(lines[after])
                )),
                caption(&message_text).is_text_selection_enabled(true),
                timing_view(!in_timing_view),
                occurrence,
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(4.0)
                    .children((
                        entry(before, "Open Before", "Open Before log entry"),
                        entry(after, "Open After", "Open After log entry"),
                    )),
            ))
        } else {
            View::empty()
        };
        Expander::new()
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .automation_name(&trimmed)
            .is_expanded(expanded.is_some())
            .on_is_expanded_changed(ctx.callback(move |open| {
                message(Action::Navigate(visit.clone(), Change::Expand(index, open)))
            }))
            .slots([
                SlotView::new(
                    ExpanderSlot::Header,
                    StackPanel::new().spacing(2.0).children((
                        caption(&trimmed),
                        caption(&counts),
                        timing_view(in_timing_view),
                    )),
                ),
                SlotView::new(ExpanderSlot::Content, details),
            ])
    }

    fn entry(
        &self,
        visit: &Arc<()>,
        target: EntryTarget,
        side: usize,
    ) -> Option<inventory::saved_log::Entry> {
        if !Arc::ptr_eq(&self.visit, visit) || self.pending.is_some() {
            return None;
        }
        let capture = self.model.captures.get(side)?;
        let mut entry = inventory::saved_log::Entry {
            archive: self
                .model
                .archive_path()
                .map(|path| (path.to_owned(), [Side::Before, Side::After][side])),
            path: capture.path.clone(),
            source: capture.file.clone(),
            header: capture.header.clone(),
            number: None,
            occurrence: None,
        };
        if let EntryTarget::Order(ticket, point) = target {
            entry.number = Some(self.order_line(&ticket, point, side)?);
        } else if let EntryTarget::Occurrence(target) = target {
            if self.expanded != Some(target) {
                return None;
            }
            let row = self
                .page
                .rows
                .get(target.index.checked_sub(self.page.first)?)?;
            let number = target.lines(row)[side];
            if number == 0 {
                return None;
            }
            entry.number = Some(number);
            entry.occurrence = inventory::saved_log::Position::new(
                row,
                side,
                capture.header.dropped,
                self.model.grouping.as_deref(),
                target.last,
            );
        }
        Some(entry)
    }

    fn navigate(&mut self, change: Change, ctx: &ComponentContext<TerminalApp>) {
        match change {
            Change::EditFilter(text) => self.draft.text = text,
            Change::FilterRegex(value) => self.draft.regex = value,
            Change::FilterCase(value) => self.draft.match_case = value,
            Change::FilterWholeWord(value) => self.draft.whole_word = value,
            Change::Library(action) => {
                let visit = self.visit.clone();
                let Some(query) = self.library.update(action, &self.draft, ctx, move |a| {
                    message(Action::Navigate(visit.clone(), Change::Library(a)))
                }) else {
                    return;
                };
                self.draft = query;
            }
            Change::EditGrouping(text) => self.grouping_draft = text,
            Change::OrderExpanded(open) => return self.toggle_order(open, ctx),
            Change::GroupingExpanded(open) => {
                self.grouping_open = open;
                return;
            }
            Change::Expand(index, true) => {
                if self.expanded.is_none_or(|entry| entry.index != index) {
                    let last = self.page.selection.sort == Sort::Last
                        && index
                            .checked_sub(self.page.first)
                            .and_then(|offset| self.page.rows.get(offset))
                            .is_some_and(|row| row.occurrences.count.iter().any(|&n| n > 1));
                    self.expanded = Some(Expanded { index, last });
                }
                return;
            }
            Change::Expand(index, false) => {
                if self.expanded.is_some_and(|entry| entry.index == index) {
                    self.expanded = None;
                }
                return;
            }
            Change::LastOccurrence(index, last) => {
                if self.pending.is_none()
                    && let Some(entry) = &mut self.expanded
                    && entry.index == index
                {
                    entry.last = last;
                }
                return;
            }
            _ => return self.load_page(change, ctx),
        }
        self.error = None;
    }

    fn load_page(&mut self, change: Change, ctx: &ComponentContext<TerminalApp>) {
        if self.pending.is_some() {
            return;
        }
        let mut selection = self.page.selection.clone();
        let mut first = 0;
        let regroup = matches!(change, Change::ApplyGrouping);
        let grouping = self.grouping_text().filter(|_| regroup).map(str::to_owned);
        let reuse = match change {
            Change::Category(index) => {
                let groups = Group::choices(self.model.timing_table().is_some());
                let Some(&group) = groups.get(index) else {
                    return;
                };
                if group == selection.group {
                    return;
                }
                selection.group = group;
                false
            }
            Change::Sort(index) => {
                let Some(&sort) = Sort::ALL.get(index) else {
                    return;
                };
                if sort == selection.sort {
                    return;
                }
                selection.sort = sort;
                false
            }
            Change::ApplyFilter if self.filter_changed() => {
                selection.filter = self.draft.clone();
                self.library.close();
                false
            }
            Change::ApplyGrouping if grouping != self.model.grouping => false,
            Change::Page(index) if index < self.page.table.len && index != self.page.first => {
                first = index;
                true
            }
            Change::Swap => {
                selection.swapped = !selection.swapped;
                selection.sort != Sort::Last && selection.group == selection.group.swapped()
            }
            _ => return,
        };
        let reused = reuse.then(|| self.page.table.clone());
        let model = self.model.clone();
        let pending = Pending::new();
        let ticket = pending.ticket.clone();
        let cancel = pending.cancel.clone();
        let visit = self.visit.clone();
        self.pending = Some(pending);
        self.error = None;
        let rejected = message(Action::PageReady(
            visit.clone(),
            ticket.clone(),
            Err("Log comparison worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = (|| -> anyhow::Result<PageUpdate> {
                    let model = if regroup {
                        Arc::new(model.regroup(grouping, &cancel)?)
                    } else {
                        model
                    };
                    let page = Page::load(selection, &model, reused, first, &cancel)?;
                    Ok(PageUpdate { model, page })
                })()
                .map_err(|error| format!("{error:#}"));
                message(Action::PageReady(visit, ticket, result))
            },
            rejected,
        );
    }
}

fn timing_caption(timing: FirstTiming) -> String {
    let format = |ms| format!("{}.{:03} s", ms / 1000, ms % 1000);
    let [before, after] = [timing.before_ms as u64, timing.after_ms as u64];
    format!(
        "Since window start · Before {} · After {} · Shift {}",
        format(before),
        format(after),
        signed_delta(before, after, format)
    )
}

fn is_docker_event_comparison(model: &Comparison) -> bool {
    model
        .captures
        .iter()
        .all(|capture| capture.header.is_docker_events())
}

fn docker_metric_label(metric: DockerMetric) -> &'static str {
    match metric {
        DockerMetric::Cpu => "CPU",
        DockerMetric::Memory => "Memory used",
        DockerMetric::MemoryLimit => "Memory limit usage",
    }
}

fn docker_sample_caption(sample: &DockerSampleContext) -> String {
    let metric = docker_metric_label(sample.metric);
    let reading = match (sample.metric, sample.value) {
        (_, None) => "unavailable".into(),
        (DockerMetric::Memory, Some(value)) => format!("{value} B"),
        (_, Some(value)) => format_percent(value),
    };
    let description = match sample.kind {
        DockerSampleKind::Trend => metric.to_owned(),
        DockerSampleKind::ObservedPeak => format!("Observed {metric} peak"),
    };
    format!(
        "{description} {reading} · +{} s · {}",
        sample.offset_seconds,
        format_sample_time(sample.sampled_at.fixed_offset())
    )
}

fn docker_verdict_caption(recorded: &RecordedDockerVerdict<'_>) -> String {
    let verdict = recorded.verdict;
    let amount = |value| match recorded.metric {
        DockerMetric::Memory => format!("{value} B"),
        _ => format_points(value),
    };
    let mut summary = format!(
        "Recorded {} verdict · {} · Limit {} · Observed increase {}",
        docker_metric_label(recorded.metric),
        verdict.outcome.label(),
        amount(verdict.maximum),
        amount(verdict.observed_increase),
    );
    if let Some(reason) = verdict.reason {
        summary.push_str(" · ");
        summary.push_str(reason.label());
    }
    summary
}

fn reversed_verdict_roles(
    verdict: Option<&RecordedDockerVerdict<'_>>,
    displayed_before: usize,
) -> [Option<&'static str>; 2] {
    if verdict.is_some_and(|verdict| verdict.original_before != displayed_before) {
        [Some("After"), Some("Before")]
    } else {
        [None, None]
    }
}

fn capture_card(
    side: &str,
    capture: &Capture,
    original_role: Option<&str>,
    open: View,
    watch_action: View,
) -> View {
    let header = &capture.header;
    let scope = match header.scope {
        Scope::Recent => caption("Recent entries"),
        Scope::Retained => caption("Retained live output"),
        Scope::SftpFile => caption(w11term::ssh::health::log_snapshot::SFTP_FILE_SCOPE),
        Scope::Range(range) => inventory::range_caption(range),
    };
    let mut coverage = format!("{} lines compared", capture.compared);
    if capture.skipped > 0 {
        coverage.push_str(&format!(" · {} long lines skipped", capture.skipped));
    }
    if header.dropped > 0 {
        coverage.push_str(&format!(" · {} earlier lines dropped", header.dropped));
    }
    if header.shortened {
        coverage.push_str(" · ");
        coverage.push_str(header.shortened_label());
    }
    StackPanel::new().spacing(3.0).children((
        Grid::new()
            .columns([GridLength::Auto, GridLength::Star(1.0)])
            .column_spacing(6.0)
            .children((
                open,
                caption(&format!("{side} · {}", safe_text(&capture.name())))
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Center),
            )),
        original_role.map_or_else(View::empty, |role| {
            caption(&format!("Original verdict side · {role}")).into()
        }),
        caption(&format!("SSH {}", safe_text(&header.endpoint))),
        caption(&safe_text(&header.source)),
        header
            .docker_sample
            .as_ref()
            .map_or_else(View::empty, |sample| {
                StackPanel::new().spacing(3.0).children((
                    caption(&format!(
                        "Recording · {}",
                        safe_text(&sample.recording_name)
                    )),
                    caption(&docker_sample_caption(sample)),
                ))
            }),
        header
            .watch_round
            .as_ref()
            .map_or_else(View::empty, |round| {
                caption(&format!(
                    "{} · Completed {}",
                    round.caption(),
                    round.local_completion()
                ))
                .into()
            }),
        scope,
        header.boot.as_ref().map_or_else(View::empty, |boot| {
            caption(&format!("Journal boot · {}", boot.as_str())).into()
        }),
        if header.severity != w11term::ssh::health::JournalSeverity::All {
            caption(&format!("Journal severity · {}", header.severity.label())).into()
        } else {
            View::empty()
        },
        caption(&coverage),
        watch_action,
    ))
}

impl TerminalApp {
    pub(in crate::app) fn submit_log_comparison(
        &mut self,
        id: u64,
        grouping: bool,
        ctx: &ComponentContext<Self>,
    ) {
        if self.health.open
            && let Some(saved::ViewState::LogComparison(State::Ready(browser))) =
                &mut self.health.saved
            && browser.view_id == id
            && (!grouping || browser.grouping_open)
        {
            browser.navigate(
                if grouping {
                    Change::ApplyGrouping
                } else {
                    Change::ApplyFilter
                },
                ctx,
            );
        }
    }

    pub(in crate::app) fn compare_saved_health_logs(
        &mut self,
        paths: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        self.load_saved_health_log_comparison(Source::Snapshots(paths), ctx)
    }

    pub(in crate::app) fn open_archived_health_log_comparison(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        self.load_saved_health_log_comparison(Source::Archive(path), ctx)
    }

    fn load_saved_health_log_comparison(
        &mut self,
        source: Source,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        self.health.open = true;
        self.load_health_log_comparison(source, Pending::new(), ctx);
        true
    }

    pub(in crate::app) fn compare_triage_journals(
        &mut self,
        source: flame_graph::Connection,
        windows: w11term::triage_comparison::JournalPair,
        scope: w11term::ssh::health::HostJournal,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(session) = self
            .triage_session()
            .filter(|session| session.pane_id == source.pane)
        else {
            return;
        };
        let choice = w11term::ssh::health::log_snapshot::capture::JournalChoice::from(scope);
        let requests = windows
            .ranges
            .map(|range| choice.options(JournalSeverity::All, None, Some(range)));
        if requests.iter().any(|options| options.validate().is_err()) {
            return;
        }
        let targets = (|| {
            Ok([
                session.health_target(source.generation)?,
                session.health_target(source.generation)?,
            ])
        })();

        let borrowed_health = self.active_health_capture() == Some(super::Capture::Triage);
        if borrowed_health {
            self.health.capture_return = None;
        } else {
            self.close_health();
        }
        // Keep the exact comparison, interval and pin behind the two temporary snapshots.
        self.triage.open = false;
        self.health.open = true;
        self.compare_health_logs(
            Origin::Triage { borrowed_health },
            targets,
            requests.map(CaptureSource::TriageJournal),
            None,
            ctx,
        );
    }

    pub(super) fn compare_logs_from_saved_view(
        &mut self,
        origin: Origin,
        targets: anyhow::Result<[Target; 2]>,
        sources: [CaptureSource; 2],
        watches: Option<CaptureWatches>,
        ctx: &ComponentContext<Self>,
    ) {
        self.health.log_inspection = self.health.saved.take();
        self.compare_health_logs(origin, targets, sources, watches, ctx);
    }

    pub(super) fn compare_health_logs(
        &mut self,
        origin: Origin,
        targets: anyhow::Result<[Target; 2]>,
        sources: [CaptureSource; 2],
        watches: Option<CaptureWatches>,
        ctx: &ComponentContext<Self>,
    ) {
        self.health.log_comparison_origin = Some(origin);
        let [before_target, after_target] = match targets {
            Ok(targets) => targets,
            Err(error) => {
                self.health.saved = Some(saved::ViewState::LogComparison(State::Failed(format!(
                    "{error:#}"
                ))));
                return;
            }
        };
        let [(before, before_canceled), (after, after_canceled)] =
            [oneshot::channel(), oneshot::channel()];
        let mut pending = Pending::new();
        pending._capture_cancel = Some([before, after]);
        let [before_source, after_source] = sources;
        let requests = [
            CaptureRequest {
                target: before_target,
                source: before_source,
                canceled: before_canceled,
            },
            CaptureRequest {
                target: after_target,
                source: after_source,
                canceled: after_canceled,
            },
        ];
        self.load_health_log_comparison(
            Source::Live {
                requests: Box::new(requests),
                watches,
            },
            pending,
            ctx,
        );
    }

    fn load_health_log_comparison(
        &mut self,
        source: Source,
        pending: Pending,
        ctx: &ComponentContext<Self>,
    ) {
        let ticket = pending.ticket.clone();
        let cancel = pending.cancel.clone();
        self.health.saved = Some(saved::ViewState::LogComparison(State::Loading(pending)));
        let rejected = message(Action::Loaded(
            ticket.clone(),
            Err("SSH log comparison worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    Browser::open(ticket.clone(), source, &cancel)
                        .map(Some)
                        .map_err(|error| format!("{error:#}"))
                };
                message(Action::Loaded(ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn health_log_comparison_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Loaded(ticket, result) => {
                self.diagnostic_control.finish(&ticket, &result);
                if !matches!(&self.health.saved, Some(saved::ViewState::LogComparison(State::Loading(pending)))
                    if Arc::ptr_eq(&pending.ticket, &ticket))
                {
                    return;
                }
                let state = match result {
                    Ok(Some(browser)) if self.health.log_comparison_origin.is_some() => {
                        State::Ready(browser)
                    }
                    Ok(Some(browser)) => {
                        if let Some(path) = browser.model.archive_path() {
                            self.remember_diagnostic(
                                Kind::HealthLogComparison,
                                [path.to_owned()],
                                ctx,
                            );
                        } else {
                            let paths = browser
                                .model
                                .captures
                                .each_ref()
                                .map(|side| side.path.clone());
                            for path in &paths {
                                self.remember_diagnostic(Kind::HealthLog, [path.clone()], ctx);
                            }
                            self.remember_diagnostic_comparison(
                                Kind::HealthLog,
                                paths.map(|path| vec![path]),
                                ctx,
                            );
                        }
                        State::Ready(browser)
                    }
                    Ok(None) => State::Failed("Opening the SSH log comparison was canceled".into()),
                    Err(error) => State::Failed(error),
                };
                self.health.saved = Some(saved::ViewState::LogComparison(state));
            }
            Action::Navigate(visit, change) => {
                if let Some(saved::ViewState::LogComparison(State::Ready(browser))) =
                    &mut self.health.saved
                    && Arc::ptr_eq(&browser.visit, &visit)
                {
                    browser.navigate(change, ctx);
                }
            }
            Action::OrderReady(visit, ticket, result) => {
                if let Some(saved::ViewState::LogComparison(State::Ready(browser))) =
                    &mut self.health.saved
                    && Arc::ptr_eq(&browser.visit, &visit)
                {
                    browser.finish_order(ticket, result);
                }
            }
            Action::PageReady(visit, ticket, result) => {
                if let Some(saved::ViewState::LogComparison(State::Ready(browser))) =
                    &mut self.health.saved
                    && Arc::ptr_eq(&browser.visit, &visit)
                    && browser
                        .pending
                        .as_ref()
                        .is_some_and(|pending| Arc::ptr_eq(&pending.ticket, &ticket))
                {
                    browser.pending = None;
                    match result {
                        Ok(PageUpdate { model, page }) => {
                            if model.grouping != browser.model.grouping
                                || page.selection.filter != browser.page.selection.filter
                                || page.selection.swapped != browser.page.selection.swapped
                            {
                                browser.order = None;
                            }
                            browser.model = model;
                            browser.page = page;
                            browser.expanded = None;
                        }
                        Err(error) => browser.error = Some(error),
                    }
                }
            }
            Action::Export(visit, scope) => self.export_log_comparison(&visit, scope, ctx),
            Action::SaveArchive {
                visit,
                include_sources,
            } => self.save_log_comparison_archive(&visit, include_sources, ctx),
            Action::ReviewWithOpenRouter(visit) => {
                if self.health.open
                    && let Some(saved::ViewState::LogComparison(State::Ready(browser))) =
                        &self.health.saved
                    && Arc::ptr_eq(&browser.visit, &visit)
                    && browser.can_review()
                {
                    let model = browser.model.clone();
                    self.review_log_comparison_with_openrouter(
                        &model,
                        browser.page.selection.sides(),
                        browser.review_evidence(),
                        ctx,
                    );
                }
            }
            Action::InspectSource(visit, row, side) => {
                let Some(saved::ViewState::LogComparison(State::Ready(browser))) =
                    &self.health.saved
                else {
                    return;
                };
                if let Some(entry) = browser.entry(&visit, row, side)
                    && let Some(saved::ViewState::LogComparison(State::Ready(browser))) =
                        self.health.saved.take()
                {
                    self.inspect_saved_health_log(browser, entry, ctx);
                }
            }
            Action::OpenSourceWatch(visit, index) => self.open_log_source_watch(&visit, index, ctx),
            Action::SourceWatchReady(visit, ticket, result) => {
                self.finish_log_source_watch(&visit, &ticket, result, ctx);
            }
            Action::ReturnToSource(origin) => {
                if self.health.log_comparison_origin == Some(origin)
                    && matches!(&self.health.saved, Some(saved::ViewState::LogComparison(_)))
                {
                    self.health.log_comparison_origin = None;
                    match origin {
                        Origin::Triage { borrowed_health } => {
                            self.health.saved = None;
                            self.resume_triage_after_logs(borrowed_health);
                        }
                        Origin::HealthPeaks
                        | Origin::WatchRounds
                        | Origin::SingleWatch
                        | Origin::DockerSamples
                        | Origin::DockerEventSamples
                        | Origin::DockerPeakLogs
                        | Origin::DockerPeakEvents => {
                            self.return_from_saved_health_logs();
                        }
                        Origin::ServiceRuns => self.health.saved = None,
                    }
                }
            }
        }
    }
}

fn message(action: Action) -> Message {
    Message::Health(super::Action::LogComparison(action))
}
