use super::*;
use chrono::{DateTime, FixedOffset, Local};
use std::{cmp::Ordering, num::NonZeroU32};
use w11term::openrouter::Task as AnalysisTask;
use w11term::ssh::health::{
    Target,
    process_io::{IoSnapshot, StorageSample},
    process_memory::{
        CgroupMemory, LimitMargin, MemoryValue, ParentCoverage, ProcessMemory, analysis,
        report::Report as MemoryReport,
    },
    process_threads::ThreadSnapshot,
};

mod io;
pub(super) mod review;
mod threads;
mod watch;

const SAVE_MEMORY: &str = "Save process memory report…";

fn review_memory_button(enabled: bool, action: Callback<()>) -> View {
    saved::comparison_button(
        "Review process memory with OpenRouter…",
        "\u{e8f2}",
        enabled,
        action,
    )
}

#[derive(Clone, Copy)]
pub enum Kind {
    Memory,
    Threads,
    Io,
}

impl Kind {
    fn labels(self) -> (&'static str, &'static str) {
        match self {
            Self::Memory => ("Process memory", "Refresh process memory"),
            Self::Threads => ("Process threads", "Refresh process threads"),
            Self::Io => ("Process I/O", "Refresh process I/O"),
        }
    }

    fn load(
        self,
        target: Target,
        (pid, started): (NonZeroU32, u64),
        canceled: oneshot::Receiver<()>,
    ) -> anyhow::Result<Details> {
        match self {
            Self::Memory => target
                .process_memory_blocking(pid, started, canceled)
                .map(Arc::new)
                .map(Details::Memory),
            Self::Threads => target
                .process_threads_blocking(pid, started, canceled)
                .map(Arc::new)
                .map(Details::Threads),
            Self::Io => target
                .process_io_blocking(pid, started, canceled)
                .map(Arc::new)
                .map(Details::Io),
        }
    }
}

#[derive(Clone, Copy)]
pub enum MemorySection {
    Cgroup,
    Breakdown,
    Parents,
}

pub enum Action {
    Open(Arc<()>, Kind),
    Back(Arc<()>),
    Refresh(Arc<()>),
    ExpandMemory(Arc<()>, MemorySection, bool),
    SaveMemory(Arc<()>),
    InspectMemoryHistory(Arc<()>),
    ReviewMemory(Arc<()>, Arc<ProcessMemory>, bool),
    Filter(Arc<()>, String),
    Page(Arc<()>, usize),
    ThreadOrder(Arc<()>, threads::Order),
    ThreadSelection(Arc<()>, Option<u64>),
    ThreadCapture(threads::CaptureRequest),
    TraceIo(Arc<()>, std::sync::Weak<IoSnapshot>),
    Watch(Arc<()>, bool),
    InspectStorageHistory(Arc<()>),
    SaveStorageHistory(Arc<()>),
    StorageSample(Arc<()>, Result<Option<StorageSample>, String>),
    ThreadSample(Arc<()>, Result<Option<ThreadSnapshot>, String>),
    MemorySample(Arc<()>, Result<Option<Box<MemoryReport>>, String>),
    Loaded(Arc<()>, Result<Box<Reading>, String>),
}

pub struct Reading {
    details: Details,
    sampled_at: DateTime<FixedOffset>,
}

enum Details {
    Memory(Arc<ProcessMemory>),
    Threads(Arc<ThreadSnapshot>),
    Io(Arc<IoSnapshot>),
}

struct Pending {
    ticket: Arc<()>,
    _cancel: oneshot::Sender<()>,
}

pub(super) struct Browser {
    visit: Arc<()>,
    owner: Arc<()>,
    source: Connection,
    identity: (NonZeroU32, u64),
    kind: Kind,
    pending: Option<Pending>,
    reading: Option<Box<Reading>>,
    error: Option<String>,
    query: String,
    page: usize,
    thread_order: threads::Order,
    thread_selection: Option<u64>,
    memory_expanded: [bool; 3],
    watch: watch::State,
}

fn dispatch(action: Action) -> Message {
    Message::Health(super::Action::ProcessInspection(action))
}

pub(super) fn buttons(owner: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> [View; 3] {
    [Kind::Memory, Kind::Threads, Kind::Io].map(|kind| button(kind, owner.clone(), ctx))
}

fn button(kind: Kind, owner: Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
    let (name, glyph) = match kind {
        Kind::Memory => ("Inspect process memory", "\u{eea0}"),
        Kind::Threads => ("Inspect process threads", "\u{eea1}"),
        Kind::Io => ("Inspect process I/O", "\u{eda2}"),
    };
    process_tools::button(
        name,
        glyph,
        true,
        ctx.callback(move |_| dispatch(Action::Open(owner.clone(), kind))),
    )
}

impl Browser {
    pub(super) fn prepare_for_sibling(mut self) -> Option<Self> {
        self.pending = None;
        self.watch.cancel_pending();
        self.reading.is_some().then_some(self)
    }

    pub(super) fn rebind(&mut self, source: Connection, owner: Arc<()>) {
        self.visit = Arc::new(());
        self.source = source;
        self.owner = owner;
    }

    pub(super) fn back_action(&self) -> super::Action {
        super::Action::ProcessInspection(Action::Back(self.visit.clone()))
    }

    pub(super) fn labels(&self) -> (&'static str, &'static str) {
        self.kind.labels()
    }

    pub(super) fn has_filter(&self) -> bool {
        matches!(
            self.reading.as_deref().map(|reading| &reading.details),
            Some(Details::Threads(_))
        )
    }

    pub(super) fn matches_live(&self, panel: &Panel) -> bool {
        panel.process_inspection_source() == Some(self.source)
            && panel.process_inspection_identity(&self.owner) == Some(self.identity)
    }

    pub(super) fn refresh_button(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = self.visit.clone();
        let refresh = self.labels().1;
        title_tools::button(refresh)
            .grid_column(2)
            .is_enabled(self.can_refresh())
            .on_click(ctx.callback(move |_| dispatch(Action::Refresh(visit.clone()))))
            .content(
                FontIcon::new()
                    .glyph("\u{e72c}")
                    .tooltip_with(title_tools::below(refresh)),
            )
    }

    fn can_refresh(&self) -> bool {
        self.idle() && (matches!(self.kind, Kind::Io) || !self.watch.running())
    }

    fn idle(&self) -> bool {
        self.pending.is_none() && !self.watch.pending()
    }

    fn can_watch(&self, recording: &recording::State) -> bool {
        if matches!(self.kind, Kind::Io) {
            return true;
        }
        self.reading.is_some()
            && self.pending.is_none()
            && !(matches!(self.kind, Kind::Memory)
                && matches!(recording, recording::State::Running {
                    subject: recording::Subject::Process(recording::ProcessMetric::Memory, pid, started), ..
                } if (*pid, *started) == self.identity))
    }

    pub(super) fn pause_memory_watch(&mut self) {
        if matches!(self.kind, Kind::Memory) {
            self.watch.set_running(false);
        }
    }

    pub(super) fn recording_target(
        &self,
        metric: recording::ProcessMetric,
        visit: &Arc<()>,
        panel: &Panel,
    ) -> Option<(Connection, NonZeroU32, u64)> {
        (matches!(
            (self.kind, metric),
            (Kind::Io, recording::ProcessMetric::Storage)
                | (Kind::Memory, recording::ProcessMetric::Memory)
        ) && Arc::ptr_eq(visit, &self.visit)
            && self.matches_live(panel))
        .then_some((self.source, self.identity.0, self.identity.1))
    }

    pub(super) fn header_buttons(
        &self,
        recording: &recording::State,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        match self.kind {
            Kind::Io => {
                let record =
                    recording.process_button(recording::ProcessMetric::Storage, &self.visit, ctx);
                self.watch.buttons(&self.visit, record, export_idle, ctx)
            }
            Kind::Threads if self.can_watch(recording) => Border::new()
                .grid_column(1)
                .content(self.watch.toggle(&self.visit, self.kind, ctx)),
            Kind::Memory => {
                let toggle = if self.can_watch(recording) {
                    self.watch.toggle(&self.visit, self.kind, ctx)
                } else {
                    View::empty()
                };
                let record =
                    recording.process_button(recording::ProcessMetric::Memory, &self.visit, ctx);
                let visit = self.visit.clone();
                let save = if self.reading.is_some() {
                    title_tools::button(SAVE_MEMORY)
                        .is_enabled(export_idle)
                        .on_click(
                            ctx.callback(move |_| dispatch(Action::SaveMemory(visit.clone()))),
                        )
                        .content(
                            FontIcon::new()
                                .glyph("\u{e74e}")
                                .tooltip_with(title_tools::below(SAVE_MEMORY)),
                        )
                } else {
                    View::empty()
                };
                StackPanel::new()
                    .grid_column(1)
                    .orientation(Orientation::Horizontal)
                    .children((toggle, record, save))
            }
            _ => View::empty(),
        }
    }

    pub(super) fn view(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let visit = self.visit.clone();
        let pid = caption(&format!("PID {}", self.identity.0));
        let tool = match self.kind {
            Kind::Threads => self.thread_profile_button(app, ctx),
            Kind::Io => self.io_trace_button(app, ctx),
            Kind::Memory => None,
        };
        let identity = match tool {
            Some(button) => Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    pid.vertical_alignment(VerticalAlignment::Center),
                    Border::new().grid_column(1).content(button),
                )),
            None => pid.into(),
        };
        let mut views = vec![
            KeyedView::new(
                "back",
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .on_click(ctx.callback(move |_| dispatch(Action::Back(visit.clone()))))
                    .content("Back to process details"),
            ),
            KeyedView::new("identity", identity),
        ];
        if self.pending.is_some() {
            views.push(KeyedView::new(
                "loading",
                caption(match self.kind {
                    Kind::Memory => "Reading process memory…",
                    Kind::Threads => "Measuring thread CPU usage…",
                    Kind::Io => "Measuring process I/O…",
                }),
            ));
        }
        if let Some(error) = &self.error {
            let error = diagnostics::safe_text(error);
            let message = if self.reading.is_some() {
                format!("Previous reading · {error}")
            } else {
                error
            };
            views.push(KeyedView::new("error", caption(&message)));
        }
        match self.kind {
            Kind::Io => views.extend(self.watch.storage_rows(&self.visit, ctx)),
            Kind::Threads => views.extend(self.watch.thread_caption()),
            Kind::Memory => views.extend(self.watch.memory_rows(&self.visit, ctx)),
        }
        if let Some(reading) = &self.reading {
            match &reading.details {
                Details::Memory(counters) => {
                    let visit = self.visit.clone();
                    let memory = counters.clone();
                    let stale = self.error.is_some();
                    let review = review_memory_button(
                        app.can_start_analysis() && self.pending.is_none(),
                        ctx.callback(move |_| {
                            dispatch(Action::ReviewMemory(visit.clone(), memory.clone(), stale))
                        }),
                    );
                    views.push(sample_time_with_action(reading.sampled_at, Some(review)));
                    views.extend(memory_rows(counters, self.memory_expanded, |section| {
                        let visit = self.visit.clone();
                        ctx.callback(move |expanded| {
                            dispatch(Action::ExpandMemory(visit.clone(), section, expanded))
                        })
                    }));
                }
                Details::Threads(threads) => views.extend(self.thread_rows(
                    threads,
                    reading.sampled_at,
                    app.flame_graph.pending.is_none(),
                    ctx,
                )),
                Details::Io(snapshot) => {
                    views.push(sample_time(reading.sampled_at));
                    views.extend(io::rows(snapshot));
                }
            }
        }
        views
    }
}

fn sample_time(sampled_at: DateTime<FixedOffset>) -> KeyedView {
    sample_time_with_action(sampled_at, None)
}

fn sample_time_with_action(sampled_at: DateTime<FixedOffset>, action: Option<View>) -> KeyedView {
    let label = caption(&format!(
        "Sampled · {}",
        sampled_at
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M:%S %:z")
    ));
    let row = match action {
        Some(button) => Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .children((label, Border::new().grid_column(1).content(button))),
        None => label.into(),
    };
    KeyedView::new("sample-time", row)
}

fn memory_rows(
    counters: &ProcessMemory,
    sections: [bool; 3],
    change: impl Fn(MemorySection) -> Callback<bool>,
) -> Vec<KeyedView> {
    let mut rows = section(
        "Resident memory",
        counters
            .resident()
            .map(|(label, value)| (label, bytes(value))),
        "Resident memory counters unavailable",
    );
    rows.extend(section(
        "Proportional and private memory",
        counters
            .rollup()
            .map(|(label, value)| (label, bytes(value))),
        "Proportional memory unavailable",
    ));
    rows.push(memory_cgroup(counters.cgroup.as_deref(), sections, change));
    rows
}

fn memory_cgroup(
    cgroup: Option<&CgroupMemory>,
    sections: [bool; 3],
    change: impl Fn(MemorySection) -> Callback<bool>,
) -> KeyedView {
    const TITLE: &str = "Cgroup v2 memory";
    let Some(cgroup) = cgroup else {
        return KeyedView::new("cgroup", caption("Cgroup v2 memory unavailable"));
    };
    let expanded = |section: MemorySection| sections[section as usize];
    let path = cgroup_path(&cgroup.path);
    let body = if expanded(MemorySection::Cgroup) {
        let breakdown = cgroup_breakdown(
            cgroup,
            expanded(MemorySection::Breakdown),
            change(MemorySection::Breakdown),
        );
        let parents = cgroup_parents(
            cgroup,
            expanded(MemorySection::Parents),
            change(MemorySection::Parents),
        );
        memory_cgroup_rows(cgroup, breakdown, parents)
    } else {
        View::empty()
    };
    KeyedView::new(
        "cgroup",
        Expander::new()
            .automation_name(TITLE)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(expanded(MemorySection::Cgroup))
            .on_is_expanded_changed(change(MemorySection::Cgroup))
            .slots([
                SlotView::new(ExpanderSlot::Header, detail(TITLE, &path)),
                SlotView::new(ExpanderSlot::Content, body),
            ]),
    )
}

fn cgroup_path(raw: &[u8]) -> String {
    diagnostics::safe_text(&String::from_utf8_lossy(raw))
}

fn memory_value((label, value): (&'static str, MemoryValue)) -> (&'static str, String) {
    let value = match value {
        MemoryValue::Bytes(size) => bytes(size),
        MemoryValue::Unlimited => "Unlimited".into(),
    };
    (label, value)
}

fn limit_margin((label, reading): (&'static str, LimitMargin<'_>)) -> (&'static str, String) {
    let difference = reading.usage.abs_diff(reading.limit);
    let value = match reading.usage.cmp(&reading.limit) {
        Ordering::Less => format!("{} below", bytes(difference)),
        Ordering::Equal => "At limit".into(),
        Ordering::Greater => format!("{} above", bytes(difference)),
    };
    (label, format!("{value} · {}", cgroup_path(reading.path)))
}

fn cgroup_parents(cgroup: &CgroupMemory, expanded: bool, on_change: Callback<bool>) -> View {
    const TITLE: &str = "Parent cgroup limits";
    let Some(coverage) = cgroup.parent_coverage() else {
        return View::empty();
    };
    let status = match coverage {
        ParentCoverage::MountRoot if cgroup.parents().next().is_none() => {
            "No parent groups visible on this mount"
        }
        ParentCoverage::MountRoot => "Read through the visible mount root",
        ParentCoverage::Partial => "Parent scan incomplete",
    };
    let header = cgroup.tightest_parent_hard_limit().map_or_else(
        || caption(TITLE).into(),
        |(path, limit)| {
            detail(
                TITLE,
                &format!(
                    "Tightest visible parent cap {} · {}",
                    bytes(limit),
                    cgroup_path(path)
                ),
            )
        },
    );
    let content = if expanded {
        let rows = cgroup.parents().enumerate().map(|(index, (path, parent))| {
            let mut counters = parent.sizes().map(memory_value).peekable();
            let reading = if counters.peek().is_none() {
                caption("Parent memory counters unavailable").into()
            } else {
                StackPanel::new().keyed_children(
                    counters.map(|(label, value)| KeyedView::new(label, detail(label, &value))),
                )
            };
            KeyedView::new(
                index.to_string(),
                StackPanel::new()
                    .spacing(3.0)
                    .children((caption(&cgroup_path(path)), reading)),
            )
        });
        StackPanel::new().spacing(6.0).keyed_children(
            std::iter::once(KeyedView::new("coverage", caption(status))).chain(rows),
        )
    } else {
        View::empty()
    };
    Expander::new()
        .automation_name(TITLE)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .is_expanded(expanded)
        .on_is_expanded_changed(on_change)
        .slots([
            SlotView::new(ExpanderSlot::Header, header),
            SlotView::new(ExpanderSlot::Content, content),
        ])
}

fn cgroup_breakdown(cgroup: &CgroupMemory, expanded: bool, on_change: Callback<bool>) -> View {
    const TITLE: &str = "Group memory breakdown";
    if cgroup.memory_breakdown().next().is_none() && cgroup.reclaim_counters().next().is_none() {
        return caption("Group memory breakdown unavailable").into();
    }
    let content = if expanded {
        let memory = section(
            "Memory by type",
            cgroup
                .memory_breakdown()
                .map(|(label, value)| (label, bytes(value))),
            "Memory type counters unavailable",
        );
        let reclaim = section(
            "Cumulative reclaim and fault counts",
            cgroup
                .reclaim_counters()
                .map(|(label, value)| (label, value.to_string())),
            "Reclaim and fault counters unavailable",
        );
        StackPanel::new().spacing(6.0).keyed_children(
            std::iter::once(KeyedView::new(
                "overlap",
                caption("File cache includes shared memory. Kernel memory includes slab and page tables."),
            )).chain(memory).chain(reclaim),
        )
    } else {
        View::empty()
    };
    Expander::new()
        .automation_name(TITLE)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .is_expanded(expanded)
        .on_is_expanded_changed(on_change)
        .slots([
            SlotView::new(ExpanderSlot::Header, caption(TITLE)),
            SlotView::new(ExpanderSlot::Content, content),
        ])
}

fn memory_cgroup_rows(cgroup: &CgroupMemory, breakdown: View, parents: View) -> View {
    let rows = section(
        "Group memory and swap",
        cgroup.sizes().map(memory_value),
        "Group memory and swap counters unavailable",
    );
    let events = section(
        "Local memory events",
        cgroup
            .events()
            .map(|(label, value)| (label, value.to_string())),
        "Local memory events unavailable",
    );
    let margins = section(
        "Tightest measured limit margins",
        cgroup.limit_margins().map(limit_margin),
        "No finite limits with measured usage",
    );
    let pressure = section(
        "Cgroup memory pressure",
        [
            ("Some memory stalls", cgroup.pressure.some),
            ("Full memory stalls", cgroup.pressure.full),
        ]
        .into_iter()
        .filter_map(|(label, averages)| {
            let [short, medium, long] = averages?;
            Some((
                label,
                format!("10 s {short:.2}% · 1 min {medium:.2}% · 5 min {long:.2}%"),
            ))
        }),
        "Cgroup memory pressure unavailable",
    );
    StackPanel::new().keyed_children(
        rows.into_iter()
            .chain(std::iter::once(KeyedView::new("breakdown", breakdown)))
            .chain(margins)
            .chain(pressure)
            .chain(std::iter::once(KeyedView::new("parents", parents)))
            .chain(events),
    )
}

fn section(
    title: &'static str,
    counters: impl Iterator<Item = (&'static str, String)>,
    unavailable: &'static str,
) -> Vec<KeyedView> {
    let mut rows: Vec<_> = counters
        .map(|(label, value)| KeyedView::new(label, detail(label, &value)))
        .collect();
    if rows.is_empty() {
        rows.push(KeyedView::new(title, caption(unavailable)));
    } else {
        rows.insert(0, KeyedView::new(title, caption(title)));
    }
    rows
}

impl TerminalApp {
    fn inspection_capture_source(&self, view: &Browser) -> Option<flame_graph::Connection> {
        let panel = &self.health;
        let source = self.profile_connection()?;
        (panel.open
            && panel.saved.is_none()
            && panel.log_inspection.is_none()
            && panel.trace_draft.is_none()
            && view.matches_live(panel)
            && source.pane == view.source.pane
            && source.generation == view.source.generation)
            .then_some(source)
    }

    fn prepare_inspection_capture(&mut self) -> Option<flame_graph::Connection> {
        if self.picker.is_some() || self.switcher.is_some() || !self.can_open_window_dialog() {
            return None;
        }
        let source = self.inspection_capture_source(self.health.process_inspection.as_ref()?)?;
        // Retire outstanding reads and clicks while preserving the schedule
        // and the paused/running state for Back.
        let view = self.health.process_inspection.as_mut()?;
        view.watch.suspend_for_capture();
        view.visit = Arc::new(());
        Some(source)
    }

    pub(super) fn process_inspection_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        if self.health.trace_draft.is_some() {
            return;
        }
        if let Action::ThreadCapture(request) = action {
            self.capture_from_threads(request);
            return;
        }
        if let Action::TraceIo(visit, snapshot) = action {
            self.trace_io(&visit, &snapshot);
            return;
        }
        if let Action::Open(owner, kind) = action {
            if self.health.process_inspection.is_none()
                && self.health.handles.is_none()
                && let Some(identity) = self.health.process_inspection_identity(&owner)
                && let Some(source) = self.health.process_inspection_source()
            {
                self.health.process_inspection = Some(Browser {
                    visit: Arc::new(()),
                    owner,
                    source,
                    identity,
                    kind,
                    pending: None,
                    reading: None,
                    error: None,
                    query: String::new(),
                    page: 0,
                    thread_order: threads::Order::default(),
                    thread_selection: None,
                    memory_expanded: [false; 3],
                    watch: watch::State::default(),
                });
                self.load_process_inspection(ctx);
            }
            return;
        }
        if let Action::ReviewMemory(visit, memory, stale) = action {
            if let Some(current) = &self.health.process_inspection
                && Arc::ptr_eq(&current.visit, &visit)
                && current.pending.is_none()
                && current.error.is_some() == stale
                && current.matches_live(&self.health)
                && let Some(Reading {
                    details: Details::Memory(active),
                    ..
                }) = current.reading.as_deref()
                && Arc::ptr_eq(active, &memory)
                && self.health_log_session().is_some_and(|session| {
                    session.pane_id == current.source.pane
                        && session.ssh_connection_generation() == Some(current.source.generation)
                })
            {
                self.review_detached_text(
                    AnalysisTask::ProcessMemory,
                    analysis::snapshot(&memory, stale),
                    ctx,
                );
            }
            return;
        }
        if let Action::InspectMemoryHistory(visit) = action {
            self.inspect_watched_memory(&visit);
            return;
        }
        let Some(inspection) = &mut self.health.process_inspection else {
            return;
        };
        match action {
            Action::Back(visit) if Arc::ptr_eq(&inspection.visit, &visit) => {
                self.health.process_inspection = None
            }
            Action::Refresh(visit)
                if Arc::ptr_eq(&inspection.visit, &visit) && inspection.can_refresh() =>
            {
                inspection.leave_thread_sample();
                self.load_process_inspection(ctx);
            }
            Action::ExpandMemory(visit, section, expanded)
                if Arc::ptr_eq(&inspection.visit, &visit) =>
            {
                inspection.memory_expanded[section as usize] = expanded;
            }
            Action::SaveMemory(visit) if Arc::ptr_eq(&inspection.visit, &visit) => {
                self.save_process_memory(ctx);
            }
            Action::Filter(visit, query)
                if Arc::ptr_eq(&inspection.visit, &visit) && inspection.query != query =>
            {
                inspection.query = query;
                inspection.page = 0;
            }
            Action::Page(visit, page) if Arc::ptr_eq(&inspection.visit, &visit) => {
                inspection.page = page;
            }
            Action::ThreadSelection(visit, slot)
                if Arc::ptr_eq(&inspection.visit, &visit)
                    && matches!(inspection.kind, Kind::Threads)
                    && inspection.pending.is_none() =>
            {
                inspection.select_thread_sample(slot);
            }
            Action::ThreadOrder(visit, order)
                if Arc::ptr_eq(&inspection.visit, &visit)
                    && matches!(inspection.kind, Kind::Threads)
                    && inspection.thread_selection.is_none()
                    && inspection.watch.thread_history().is_some()
                    && inspection.thread_order != order =>
            {
                inspection.thread_order = order;
                inspection.page = 0;
            }
            Action::Watch(visit, enabled)
                if inspection.can_watch(&self.health.recording)
                    && Arc::ptr_eq(&inspection.visit, &visit) =>
            {
                if enabled {
                    inspection.leave_thread_sample();
                }
                inspection.watch.set_running(enabled);
            }
            Action::InspectStorageHistory(visit) => self.inspect_watched_storage(&visit),
            Action::SaveStorageHistory(visit) => {
                self.save_process_storage_history(&visit, ctx);
            }
            Action::StorageSample(ticket, result) if matches!(inspection.kind, Kind::Io) => {
                inspection.watch.finish(&ticket, result)
            }
            Action::MemorySample(ticket, result) if matches!(inspection.kind, Kind::Memory) => {
                match inspection.watch.finish_memory(&ticket, result) {
                    Some(Ok(reading)) => {
                        inspection.reading = Some(Box::new(reading));
                        inspection.error = None;
                    }
                    Some(Err(error)) => inspection.error = Some(error),
                    None => {}
                }
            }
            Action::ThreadSample(ticket, result) if matches!(inspection.kind, Kind::Threads) => {
                if let Some(reading) = inspection.watch.finish_threads(&ticket, result) {
                    inspection.reading = Some(Box::new(reading));
                    inspection.error = None;
                }
            }
            Action::Loaded(ticket, result)
                if inspection
                    .pending
                    .take_if(|pending| Arc::ptr_eq(&pending.ticket, &ticket))
                    .is_some() =>
            {
                match result {
                    Ok(reading) => inspection.reading = Some(reading),
                    Err(error) => inspection.error = Some(error),
                }
            }
            _ => {}
        }
    }

    fn save_process_memory(&mut self, ctx: &ComponentContext<Self>) {
        if self.export.pending.is_some() {
            return;
        }
        let Some(inspection) = &self.health.process_inspection else {
            return;
        };
        let Some(Reading {
            details: Details::Memory(memory),
            sampled_at,
        }) = inspection.reading.as_deref()
        else {
            return;
        };
        let source = inspection.source;
        let Some(link) = self
            .health_log_session()
            .filter(|session| session.pane_id == source.pane)
            .and_then(|session| session.ssh_connection_at(source.generation))
        else {
            return;
        };
        let (host, user, port, _) = link.verified_endpoint();
        let report = MemoryReport::new(
            (host, user, port),
            inspection.identity,
            *sampled_at,
            inspection.error.is_some(),
            memory.clone(),
        );
        self.begin_text_export(
            text_export::Subject::SshProcessMemory(inspection.identity.0.get()),
            move |file| report.write(file).map_err(std::io::Error::other),
            ctx,
        );
    }

    fn load_process_inspection(&mut self, ctx: &ComponentContext<Self>) {
        let Some(inspection) = &self.health.process_inspection else {
            return;
        };
        let Connection { pane, generation } = inspection.source;
        let identity = inspection.identity;
        let kind = inspection.kind;
        let target = self
            .health_log_session()
            .filter(|session| session.pane_id == pane)
            .context("The selected SSH pane changed")
            .and_then(|session| session.health_target(generation));
        let inspection = self.health.process_inspection.as_mut().unwrap();
        inspection.error = None;
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                inspection.error = Some(error.to_string());
                return;
            }
        };
        let (cancel, canceled) = oneshot::channel();
        let ticket = Arc::new(());
        inspection.pending = Some(Pending {
            ticket: ticket.clone(),
            _cancel: cancel,
        });
        let rejected = dispatch(Action::Loaded(
            ticket.clone(),
            Err("Process inspection worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = kind
                    .load(target, identity, canceled)
                    .map(|details| {
                        Box::new(Reading {
                            details,
                            sampled_at: Local::now().fixed_offset(),
                        })
                    })
                    .map_err(|error| format!("{error:#}"));
                dispatch(Action::Loaded(ticket, result))
            },
            rejected,
        );
    }
}
