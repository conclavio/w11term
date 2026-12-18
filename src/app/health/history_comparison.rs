use super::*;
use super::{report::RecordedHistory, resource_history::saved_view};
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};
use w11term::{
    diagnostic_history::Kind,
    diagnostic_text::signed_delta,
    ssh::health::{
        HostJournal, JournalSeverity,
        saved::{
            display,
            history::{
                Comparison, HistoryHeader, Measurement, RESOURCE_GROUPS as GROUPS, Resource, Unit,
                format_sample_time as local_time,
            },
        },
    },
};

mod budgets;
mod oom;
mod peak_journal;

pub(super) const TITLE: &str = "SSH Health history comparison";
const SWAP: &str = "Swap Before and After histories";
const SAVE: &str = "Save reopenable SSH Health history comparison…";
const MARKDOWN: &str = "Export history comparison as Markdown…";
pub(super) const COMPARE_RECORDING: &str = "Compare with saved SSH Health history…";
const PAGE_SIZE: usize = 20;
const SIDES: [&str; 2] = ["Before", "After"];

pub enum Action {
    Loaded(Arc<()>, Result<Option<Box<Browser>>, String>),
    ChooseRecordingBaseline(Arc<()>),
    RecordingCompared(Arc<()>, Result<Option<Box<Browser>>, String>),
    ReturnToRecording(Arc<()>),
    Change(Arc<()>, Change),
    Save(Arc<()>, Export),
    SaveBudget(Arc<()>, Arc<budgets::Request>),
    OpenOomJournal(oom::Request),
    OpenPeakJournal(peak_journal::Request, HostJournal),
    ComparePeakJournals(
        peak_journal::PairRequest,
        peak_journal::CaptureChoice,
        JournalSeverity,
    ),
    FindPeakServices(peak_journal::PairRequest),
    PeakServicesFinished(Arc<()>, peak_journal::ServiceScan),
}

pub enum Export {
    Archive,
    Markdown,
}

#[derive(Clone)]
pub enum Change {
    Group(usize),
    Filter(String),
    ChangesOnly(bool),
    Page(usize),
    Select { row: usize, revision: u64 },
    OomExpanded(bool),
    Swap,
}

pub(super) enum State {
    Loading(Arc<()>),
    Ready(Box<Browser>),
    Failed(String),
}

impl State {
    pub(super) fn comparison_back(&self) -> Option<Message> {
        let Self::Ready(browser) = self else {
            return None;
        };
        browser.return_recording.as_ref()?;
        Some(message(Action::ReturnToRecording(browser.visit.clone())))
    }

    pub(super) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading(ticket) => Some(ticket.clone()),
            _ => None,
        }
    }

    pub(super) fn renew_log_visit(&mut self) {
        if let Self::Ready(browser) = self {
            browser.visit = Arc::new(());
        }
    }

    pub(super) fn view(
        &self,
        export_idle: bool,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let mut back = None;
        let (body, action) = match self {
            Self::Loading(_) => (caption("Opening SSH Health histories…").into(), None),
            Self::Failed(error) => (caption(&display(error)).into(), None),
            Self::Ready(browser) => {
                if browser.return_recording.is_some() {
                    let visit = browser.visit.clone();
                    back = Some((
                        if matches!(&browser.source, Source::Recording { report, .. } if report.is_recent())
                        {
                            "Return to recent SSH Health history"
                        } else {
                            "Return to SSH Health recording"
                        },
                        ctx.callback(move |_| message(Action::ReturnToRecording(visit.clone()))),
                    ));
                }
                let visit = browser.visit.clone();
                let archive = visit.clone();
                let actions = StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .children((
                        saved::comparison_button(
                            SWAP,
                            "\u{e8ab}",
                            true,
                            browser.callback(Change::Swap, ctx),
                        ),
                        saved::comparison_button(
                            MARKDOWN,
                            "\u{e72d}",
                            export_idle,
                            ctx.callback(move |_| {
                                message(Action::Save(visit.clone(), Export::Markdown))
                            }),
                        ),
                        saved::comparison_button(
                            SAVE,
                            "\u{e74e}",
                            export_idle,
                            ctx.callback(move |_| {
                                message(Action::Save(archive.clone(), Export::Archive))
                            }),
                        ),
                    ));
                (browser.view(export_idle, app, ctx), Some(actions))
            }
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        TITLE,
                        "Close SSH Health history comparison",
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

struct Row {
    measurement: Measurement,
    group: usize,
    folded: String,
}

enum Source {
    Histories([PathBuf; 2]),
    Archive(PathBuf),
    Recording {
        baseline: PathBuf,
        report: Arc<RecordedHistory>,
    },
}

pub struct Browser {
    visit: Arc<()>,
    model: Arc<Comparison>,
    source: Source,
    return_recording: Option<Box<saved_view::State>>,
    headers: [HistoryHeader; 2],
    rows: Vec<Row>,
    visible: Vec<usize>,
    order: [usize; 2],
    group: usize,
    query: String,
    changes_only: bool,
    oom_expanded: bool,
    page: usize,
    selected: Option<usize>,
    list_revision: u64,
    budget_draft: Arc<Mutex<budgets::Draft>>,
    memory_budget_draft: Arc<Mutex<budgets::Draft>>,
    journal_draft: Arc<Mutex<peak_journal::Draft>>,
    service_discovery: peak_journal::ServiceDiscovery,
}

impl Browser {
    fn open(visit: Arc<()>, source: Source) -> anyhow::Result<Box<Self>> {
        let model = match &source {
            Source::Histories([before, after]) => Comparison::open(before, after)?,
            Source::Archive(path) => Comparison::open_archive(path)?,
            Source::Recording { baseline, report } => {
                let mut data = Vec::new();
                report.write(&mut data)?;
                if report.is_recent() {
                    Comparison::open_recent(baseline, data)?
                } else {
                    Comparison::open_recording(baseline, data)?
                }
            }
        };
        let headers = model.headers();
        let rows: Vec<_> = model.measurements().into_iter().map(Row::new).collect();
        let mut browser = Self {
            visit,
            model: Arc::new(model),
            source,
            return_recording: None,
            headers,
            group: rows.first().map_or(0, |row| row.group),
            rows,
            visible: Vec::new(),
            order: [0, 1],
            query: String::new(),
            changes_only: false,
            oom_expanded: false,
            page: 0,
            selected: None,
            list_revision: 0,
            budget_draft: Arc::default(),
            memory_budget_draft: Arc::default(),
            journal_draft: Arc::default(),
            service_discovery: peak_journal::ServiceDiscovery::default(),
        };
        browser.refilter();
        Ok(Box::new(browser))
    }

    fn refilter(&mut self) {
        let query = self.query.trim().to_lowercase();
        self.visible = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.group == self.group
                    && (!self.changes_only || row.measurement.changed())
                    && row.folded.contains(&query)
            })
            .map(|(index, _)| index)
            .collect();
        let position = self
            .selected
            .and_then(|id| self.visible.iter().position(|&row| row == id));
        self.page = position.map_or(0, |index| index / PAGE_SIZE);
        if position.is_none() {
            self.selected = self.visible.first().copied();
        }
        self.list_revision = self.list_revision.wrapping_add(1);
    }

    fn pages(&self) -> usize {
        self.visible.len().div_ceil(PAGE_SIZE).max(1)
    }

    fn page_rows(&self) -> &[usize] {
        let start = self.page * PAGE_SIZE;
        &self.visible[start..self.visible.len().min(start + PAGE_SIZE)]
    }

    fn apply(&mut self, change: Change) -> bool {
        match change {
            Change::Group(group) if group < GROUPS.len() && self.group != group => {
                self.group = group;
                self.refilter();
            }
            Change::Filter(query) if self.query != query => {
                self.query = query;
                self.refilter();
            }
            Change::ChangesOnly(changes_only) if self.changes_only != changes_only => {
                self.changes_only = changes_only;
                self.refilter();
            }
            Change::Page(page) if page < self.pages() && page != self.page => {
                self.page = page;
                self.selected = self.page_rows().first().copied();
                self.list_revision = self.list_revision.wrapping_add(1);
            }
            Change::Select { row, revision } if revision == self.list_revision => {
                if let Some(&id) = self.page_rows().get(row) {
                    self.selected = Some(id);
                }
            }
            Change::OomExpanded(expanded) => self.oom_expanded = expanded,
            Change::Swap => {
                self.order.swap(0, 1);
                return true;
            }
            _ => {}
        }
        false
    }

    fn callback(&self, change: Change, ctx: &ViewContext<TerminalApp>) -> Callback<()> {
        let visit = self.visit.clone();
        ctx.callback(move |_| message(Action::Change(visit.clone(), change.clone())))
    }

    fn budget_target(&self) -> Option<budgets::Target> {
        if GROUPS[self.group] == "Memory" {
            return Some(budgets::Target::Memory);
        }
        match self.rows[self.selected?].measurement.resource.as_ref()? {
            Resource::Device(device) => Some(budgets::Target::Disk(device.number)),
            _ => None,
        }
    }

    fn view(&self, export_idle: bool, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let group = self.visit.clone();
        let filter = self.visit.clone();
        let toggle = self.visit.clone();
        let content = self.list(ctx);
        let names = self.model.archive().names();
        let (archive, paths) = match &self.source {
            Source::Histories([before, after]) => (
                View::empty(),
                [Some(before.as_path()), Some(after.as_path())],
            ),
            Source::Archive(path) => (
                caption(&display(&path.to_string_lossy())).into(),
                [None, None],
            ),
            Source::Recording { baseline, .. } => (View::empty(), [Some(baseline.as_path()), None]),
        };
        StackPanel::new().spacing(9.0).children((
            archive,
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
                .column_spacing(10.0)
                .keyed_children(self.order.into_iter().enumerate().map(|(index, source)| {
                    KeyedView::new(
                        SIDES[index],
                        metadata(
                            SIDES[index],
                            names[source],
                            paths[source],
                            &self.headers[source],
                            index,
                        ),
                    )
                })),
            self.model
                .resource_scope_notice()
                .map_or_else(View::empty, |notice| caption(notice).into()),
            oom::view(self, app.triage_session(), export_idle, ctx),
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    ComboBox::new()
                        .automation_name("History resource group")
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .items_source(GROUPS)
                        .selected_index(Some(self.group))
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index.map_or(Message::ControlIdle, |index| {
                                message(Action::Change(group.clone(), Change::Group(index)))
                            })
                        })),
                    CheckBox::new()
                        .automation_name("Changes only")
                        .grid_column(1)
                        .is_checked(self.changes_only)
                        .on_is_checked_changed(ctx.callback(move |enabled| {
                            message(Action::Change(toggle.clone(), Change::ChangesOnly(enabled)))
                        }))
                        .content("Changes only"),
                )),
            TextBox::new()
                .automation_name("Filter history measurements")
                .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                .placeholder_text("Filter measurements")
                .text(&self.query)
                .on_text_changed(ctx.callback(move |query| {
                    message(Action::Change(filter.clone(), Change::Filter(query)))
                })),
            content,
            self.budget_target().map_or_else(View::empty, |target| {
                let draft = match target {
                    budgets::Target::Memory => &self.memory_budget_draft,
                    budgets::Target::Disk(_) => &self.budget_draft,
                };
                budgets::view(
                    &self.visit,
                    &self.model,
                    draft,
                    target,
                    self.order[0] == 1,
                    export_idle,
                    ctx,
                )
            }),
            self.selected
                .map_or_else(View::empty, |id| self.selection(id, app, export_idle, ctx)),
        ))
    }

    fn list(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let rows = self.page_rows();
        if rows.is_empty() {
            return caption("No matching measurements").into();
        }
        let selected = self
            .selected
            .and_then(|id| rows.iter().position(|&row| row == id));
        let visit = self.visit.clone();
        let revision = self.list_revision;
        let list = ListView::new()
            .automation_name("History peak comparisons")
            .max_height(245.0)
            .selected_index(selected)
            .on_selection_changed(ctx.callback(move |row: Option<usize>| {
                row.map_or(Message::ControlIdle, |row| {
                    message(Action::Change(
                        visit.clone(),
                        Change::Select { row, revision },
                    ))
                })
            }))
            .collection_slot(
                ListViewSlot::Items,
                rows.iter().map(|&id| {
                    let row = &self.rows[id];
                    let name = row.name(self.order);
                    KeyedView::new(
                        id.to_string(),
                        ListViewItem::new().automation_name(&name).content(
                            StackPanel::new().spacing(2.0).children((
                                TextBlock::new()
                                    .text(name)
                                    .text_wrapping(TextWrapping::Wrap),
                                caption(&row.summary(self.order)),
                            )),
                        ),
                    )
                }),
            );
        let pages = self.pages();
        if pages == 1 {
            return list;
        }
        StackPanel::new().spacing(4.0).children((
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    Button::new()
                        .is_enabled(self.page > 0)
                        .on_click(self.callback(Change::Page(self.page.saturating_sub(1)), ctx))
                        .content("Previous page"),
                    caption(&format!("Page {} of {pages}", self.page + 1))
                        .vertical_alignment(VerticalAlignment::Center),
                    Button::new()
                        .is_enabled(self.page + 1 < pages)
                        .on_click(self.callback(Change::Page(self.page + 1), ctx))
                        .content("Next page"),
                )),
            list,
        ))
    }

    fn selection(
        &self,
        id: usize,
        app: &TerminalApp,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let row = &self.rows[id];
        let session = app.triage_session();
        let unit = row.measurement.metric.unit();
        let points = self.model.series(&row.measurement);
        let peak = points
            .iter()
            .flatten()
            .flatten()
            .copied()
            .max()
            .unwrap_or(0);
        let scale = match unit {
            Unit::Percent => 100,
            Unit::BasisPoints => peak.max(100),
            Unit::Count
            | Unit::BytesPerSecond
            | Unit::Microseconds
            | Unit::ThousandthsOfRequest
            | Unit::MillipagesPerSecond
            | Unit::MillifaultsPerSecond => peak.max(1),
        };
        let captions = [
            KeyedView::new(
                "name",
                TextBlock::new()
                    .text(row.name(self.order))
                    .font_size(16.0)
                    .text_wrapping(TextWrapping::Wrap),
            ),
            KeyedView::new(
                "scale",
                caption(&format!(
                    "5 s per interval · Shared scale 0–{}",
                    unit.format_value(scale, false)
                )),
            ),
            KeyedView::new(
                "peak-journal-comparison",
                peak_journal::compare_controls(self, app, id, export_idle, ctx),
            ),
        ];
        let sides = self.order.into_iter().enumerate().map(|(index, source)| {
            let label = SIDES[index];
            let evidence = row.measurement.peaks[source].as_ref().map_or_else(
                || format!("{label} peak unavailable"),
                |peak| {
                    format!(
                        "{label} peak {} · {} intervals measured · {}",
                        unit.format_value(peak.value, false),
                        peak.measured_intervals,
                        local_time(peak.sampled_at)
                    )
                },
            );
            let chart = resource_history::chart(label, points[source], scale, 12.0, |reading| {
                unit.format_value(reading, false)
            });
            KeyedView::new(
                label,
                StackPanel::new().spacing(2.0).children((
                    caption(&evidence),
                    session.map_or_else(View::empty, |session| {
                        peak_journal::button(self, session, id, index, export_idle, ctx)
                    }),
                    chart.unwrap_or_else(View::empty),
                )),
            )
        });
        Border::new()
            .padding(8.0)
            .background(Color::rgb(42, 42, 44))
            .content(
                StackPanel::new()
                    .spacing(6.0)
                    .keyed_children(captions.into_iter().chain(sides)),
            )
    }
}

impl Row {
    fn new(measurement: Measurement) -> Self {
        let (group, _) = measurement.metric.group_and_label();
        let folded = measurement.label().to_lowercase();
        Self {
            measurement,
            group,
            folded,
        }
    }

    fn name(&self, order: [usize; 2]) -> String {
        self.measurement.name(order[0] == 1)
    }

    fn summary(&self, order: [usize; 2]) -> String {
        let unit = self.measurement.metric.unit();
        let [before, after] =
            order.map(|side| self.measurement.peaks[side].as_ref().map(|peak| peak.value));
        let format = |reading: Option<u64>| {
            reading.map_or_else(
                || "Unavailable".into(),
                |reading| unit.format_value(reading, false),
            )
        };
        let mut summary = format!("Before {} · After {}", format(before), format(after));
        if let Some((before, after)) = before.zip(after) {
            let delta = signed_delta(before, after, |delta| unit.format_value(delta, true));
            summary.push_str(&format!(" · Change {delta}"));
        }
        summary
    }
}

fn metadata(
    side: &str,
    name: &str,
    path: Option<&Path>,
    header: &HistoryHeader,
    index: usize,
) -> View {
    let tooltip = path.map_or_else(|| name.to_owned(), |path| display(&path.to_string_lossy()));
    let stamp = if header.stale {
        "Stale · Last sampled"
    } else {
        "Last sampled"
    };
    StackPanel::new()
        .grid_column(index as i32)
        .spacing(3.0)
        .children((
            TextBlock::new()
                .text(format!("{side} · {name}"))
                .text_wrapping(TextWrapping::Wrap)
                .tooltip_with(title_tools::below(tooltip)),
            caption(&header.endpoint),
            caption(&format!("{stamp} {}", local_time(header.sampled_at))),
            caption(&format!(
                "{} measured · {} gaps",
                header.measured_intervals, header.missing_intervals_within_span
            )),
        ))
}

pub(super) fn message(action: Action) -> Message {
    Message::Health(super::Action::HistoryComparison(action))
}

impl TerminalApp {
    pub(in crate::app) fn compare_saved_health_histories(
        &mut self,
        paths: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.begin_health_history_comparison(Source::Histories(paths), ctx);
        true
    }

    pub(in crate::app) fn open_archived_health_history_comparison(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_health_history_comparison(Source::Archive(path), ctx);
    }

    fn begin_health_history_comparison(&mut self, source: Source, ctx: &ComponentContext<Self>) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::HistoryComparison(State::Loading(
            ticket.clone(),
        )));
        let rejected = message(Action::Loaded(
            ticket.clone(),
            Err("SSH Health history comparison worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    Browser::open(ticket.clone(), source)
                        .map(Some)
                        .map_err(|error| format!("{error:#}"))
                };
                message(Action::Loaded(ticket, result))
            },
            rejected,
        );
    }

    fn choose_recording_baseline(&mut self, visit: &Arc<()>, ctx: &ComponentContext<Self>) {
        let Some(owner) = self
            .keyboard
            .hwnd()
            .filter(|_| self.export.pending.is_none())
        else {
            return;
        };
        let Some(saved::ViewState::History(saved_view::State::Ready {
            visit: current,
            loaded,
            baseline_picker,
            baseline_error,
            ..
        })) = &mut self.health.saved
        else {
            return;
        };
        let Some(report) = loaded
            .recording()
            .filter(|_| Arc::ptr_eq(current, visit) && baseline_picker.is_none())
            .cloned()
        else {
            return;
        };
        let owner = owner.0 as usize;
        let ticket = Arc::new(());
        *baseline_picker = Some(ticket.clone());
        *baseline_error = None;
        let rejected = message(Action::RecordingCompared(
            ticket.clone(),
            Err("SSH Health history comparison worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let load = || -> anyhow::Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let Some(selection) =
                        file_picker::pick(owner, file_picker::Purpose::OpenHealthHistoryBaseline)?
                    else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    Browser::open(
                        ticket.clone(),
                        Source::Recording {
                            baseline: selection.path,
                            report,
                        },
                    )
                    .map(Some)
                };
                let result = load().map_err(|error| format!("{error:#}"));
                message(Action::RecordingCompared(ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn health_history_comparison_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Loaded(ticket, result) => {
                self.diagnostic_control.finish(&ticket, &result);
                if !matches!(&self.health.saved, Some(saved::ViewState::HistoryComparison(State::Loading(pending))) if Arc::ptr_eq(pending, &ticket))
                {
                    return;
                }
                let state = match result {
                    Ok(Some(browser)) => {
                        match &browser.source {
                            Source::Archive(path) => self.remember_diagnostic(
                                Kind::HealthHistoryComparison,
                                [path.clone()],
                                ctx,
                            ),
                            Source::Histories(paths) => {
                                for path in paths {
                                    self.remember_diagnostic(
                                        Kind::HealthHistory,
                                        [path.clone()],
                                        ctx,
                                    );
                                }
                                self.remember_diagnostic_comparison(
                                    Kind::HealthHistory,
                                    paths.clone().map(|path| vec![path]),
                                    ctx,
                                );
                            }
                            Source::Recording { .. } => {}
                        }
                        State::Ready(browser)
                    }
                    Ok(None) => State::Failed(
                        "Opening the SSH Health history comparison was canceled.".into(),
                    ),
                    Err(error) => State::Failed(error),
                };
                self.health.saved = Some(saved::ViewState::HistoryComparison(state));
            }
            Action::ChooseRecordingBaseline(visit) => self.choose_recording_baseline(&visit, ctx),
            Action::RecordingCompared(ticket, result) => {
                let Some(saved::ViewState::History(saved_view::State::Ready {
                    baseline_picker,
                    baseline_error,
                    ..
                })) = &mut self.health.saved
                else {
                    return;
                };
                if !baseline_picker
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(pending, &ticket))
                {
                    return;
                }
                *baseline_picker = None;
                match result {
                    Ok(Some(mut browser)) => {
                        if let Some(saved::ViewState::History(recording)) = self.health.saved.take()
                        {
                            browser.return_recording = Some(Box::new(recording));
                            self.health.saved =
                                Some(saved::ViewState::HistoryComparison(State::Ready(browser)));
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        *baseline_error = Some(format!(
                            "Could not compare SSH Health histories · {}",
                            display(&error)
                        ));
                    }
                }
            }
            Action::ReturnToRecording(visit) => {
                if let Some(saved::ViewState::HistoryComparison(State::Ready(browser))) =
                    &mut self.health.saved
                    && Arc::ptr_eq(&visit, &browser.visit)
                    && let Some(recording) = browser.return_recording.take()
                {
                    self.health.saved = Some(saved::ViewState::History(*recording));
                }
            }
            Action::Change(visit, change) => {
                let Some(saved::ViewState::HistoryComparison(State::Ready(browser))) =
                    &mut self.health.saved
                else {
                    return;
                };
                if Arc::ptr_eq(&visit, &browser.visit)
                    && browser.apply(change)
                    && let Source::Histories(paths) = &browser.source
                {
                    let sides = browser.order.map(|side| vec![paths[side].clone()]);
                    self.remember_diagnostic_comparison(Kind::HealthHistory, sides, ctx);
                }
            }
            Action::Save(visit, format) => {
                let Some(saved::ViewState::HistoryComparison(State::Ready(browser))) =
                    &self.health.saved
                else {
                    return;
                };
                if !Arc::ptr_eq(&visit, &browser.visit) {
                    return;
                }
                let swapped = browser.order[0] == 1;
                match format {
                    Export::Archive => {
                        let archive = browser.model.archive().clone();
                        self.begin_text_export(
                            text_export::Subject::SshHealthHistoryComparisonArchive,
                            move |file| archive.write(file, swapped),
                            ctx,
                        );
                    }
                    Export::Markdown => {
                        let model = browser.model.clone();
                        let changes_only = browser.changes_only;
                        self.begin_text_export(
                            text_export::Subject::SshHealthHistoryComparisonMarkdown,
                            move |file| model.write_markdown(file, swapped, changes_only),
                            ctx,
                        );
                    }
                }
            }
            Action::SaveBudget(visit, request) => {
                let Some(saved::ViewState::HistoryComparison(State::Ready(browser))) =
                    &self.health.saved
                else {
                    return;
                };
                if !Arc::ptr_eq(&visit, &browser.visit)
                    || browser.budget_target() != Some(request.target)
                    || (browser.order[0] == 1) != request.swapped
                {
                    return;
                }
                let model = browser.model.clone();
                self.begin_text_export(
                    request.target.export_subject(),
                    move |file| {
                        let report = request.report(&model).map_err(std::io::Error::other)?;
                        report.write(file)
                    },
                    ctx,
                );
            }
            Action::OpenPeakJournal(request, scope) => {
                self.open_comparison_peak_journal(request, scope)
            }
            Action::OpenOomJournal(request) => self.open_comparison_oom_journal(request),
            Action::ComparePeakJournals(request, source, severity) => {
                self.open_comparison_peak_journal_pair(request, source, severity, ctx)
            }
            Action::FindPeakServices(request) => self.find_peak_journal_services(request, ctx),
            Action::PeakServicesFinished(ticket, scan) => {
                if let Some(saved::ViewState::HistoryComparison(State::Ready(browser))) =
                    &mut self.health.saved
                {
                    browser.service_discovery.finish(&ticket, scan);
                }
            }
        }
    }
}
