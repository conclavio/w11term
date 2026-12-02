use super::*;
use chrono::{DateTime, FixedOffset, Local};
use std::{cmp::Ordering, num::NonZeroU32};
use w11term::ssh::health::{
    Target,
    process_io::{IoSnapshot, StorageSample},
    process_memory::{CgroupMemory, LimitMargin, MemoryValue, ParentCoverage, ProcessMemory},
    process_threads::ThreadSnapshot,
};

mod io;
mod threads;
mod watch;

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
                .map(Details::Memory),
            Self::Threads => target
                .process_threads_blocking(pid, started, canceled)
                .map(Details::Threads),
            Self::Io => target
                .process_io_blocking(pid, started, canceled)
                .map(Details::Io),
        }
    }
}

pub enum Action {
    Open(Arc<()>, Kind),
    Back(Arc<()>),
    Refresh(Arc<()>),
    ExpandMemoryCgroup(Arc<()>, bool),
    ExpandMemoryParents(Arc<()>, bool),
    Filter(Arc<()>, String),
    Page(Arc<()>, usize),
    WatchStorage(Arc<()>, bool),
    SaveStorageHistory(Arc<()>),
    StorageSample(Arc<()>, Result<StorageSample, String>),
    Loaded(Arc<()>, Result<Box<Reading>, String>),
}

pub struct Reading {
    details: Details,
    sampled_at: DateTime<FixedOffset>,
}

enum Details {
    Memory(ProcessMemory),
    Threads(ThreadSnapshot),
    Io(IoSnapshot),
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
    cgroup_expanded: bool,
    parents_expanded: bool,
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
        self.pending.is_none() && !self.watch.pending()
    }

    pub(super) fn recording_target(
        &self,
        visit: &Arc<()>,
        panel: &Panel,
    ) -> Option<(Connection, NonZeroU32, u64)> {
        (matches!(self.kind, Kind::Io)
            && Arc::ptr_eq(visit, &self.visit)
            && self.matches_live(panel))
        .then_some((self.source, self.identity.0, self.identity.1))
    }

    pub(super) fn watch_buttons(
        &self,
        recording: &recording::State,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if matches!(self.kind, Kind::Io) {
            let record = recording.process_button(&self.visit, ctx);
            self.watch.buttons(&self.visit, record, export_idle, ctx)
        } else {
            View::empty()
        }
    }

    pub(super) fn view(&self, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let visit = self.visit.clone();
        let mut views = vec![
            KeyedView::new(
                "back",
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .on_click(ctx.callback(move |_| dispatch(Action::Back(visit.clone()))))
                    .content("Back to process details"),
            ),
            KeyedView::new("identity", caption(&format!("PID {}", self.identity.0))),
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
        if matches!(self.kind, Kind::Io) {
            views.extend(self.watch.view());
        }
        if let Some(reading) = &self.reading {
            views.push(KeyedView::new(
                "sample-time",
                caption(&format!(
                    "Sampled · {}",
                    reading
                        .sampled_at
                        .with_timezone(&Local)
                        .format("%Y-%m-%d %H:%M:%S %:z")
                )),
            ));
            match &reading.details {
                Details::Memory(counters) => {
                    views.extend(section(
                        "Resident memory",
                        counters
                            .resident()
                            .map(|(label, value)| (label, bytes(value))),
                        "Resident memory counters unavailable",
                    ));
                    views.extend(section(
                        "Proportional and private memory",
                        counters
                            .rollup()
                            .map(|(label, value)| (label, bytes(value))),
                        "Proportional memory unavailable",
                    ));
                    let parent_visit = self.visit.clone();
                    let cgroup = counters.cgroup.as_deref();
                    let parents =
                        cgroup
                            .filter(|_| self.cgroup_expanded)
                            .map_or_else(View::empty, |group| {
                                cgroup_parents(
                                    group,
                                    self.parents_expanded,
                                    ctx.callback(move |expanded| {
                                        dispatch(Action::ExpandMemoryParents(
                                            parent_visit.clone(),
                                            expanded,
                                        ))
                                    }),
                                )
                            });
                    let visit = self.visit.clone();
                    views.push(memory_cgroup(
                        cgroup,
                        self.cgroup_expanded,
                        ctx.callback(move |expanded| {
                            dispatch(Action::ExpandMemoryCgroup(visit.clone(), expanded))
                        }),
                        parents,
                    ));
                }
                Details::Threads(threads) => views.extend(self.thread_rows(threads, ctx)),
                Details::Io(snapshot) => views.extend(io::rows(snapshot)),
            }
        }
        views
    }
}

fn memory_cgroup(
    cgroup: Option<&CgroupMemory>,
    expanded: bool,
    on_change: Callback<bool>,
    parents: View,
) -> KeyedView {
    const TITLE: &str = "Cgroup v2 memory";
    let Some(cgroup) = cgroup else {
        return KeyedView::new("cgroup", caption("Cgroup v2 memory unavailable"));
    };
    let path = cgroup_path(&cgroup.path);
    let body = if expanded {
        memory_cgroup_rows(cgroup, parents)
    } else {
        View::empty()
    };
    KeyedView::new(
        "cgroup",
        Expander::new()
            .automation_name(TITLE)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(expanded)
            .on_is_expanded_changed(on_change)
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

fn memory_cgroup_rows(cgroup: &CgroupMemory, parents: View) -> View {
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
    pub(super) fn process_inspection_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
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
                    cgroup_expanded: false,
                    parents_expanded: false,
                    watch: watch::State::default(),
                });
                self.load_process_inspection(ctx);
            }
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
                self.load_process_inspection(ctx);
            }
            Action::ExpandMemoryCgroup(visit, expanded)
                if Arc::ptr_eq(&inspection.visit, &visit) =>
            {
                inspection.cgroup_expanded = expanded;
            }
            Action::ExpandMemoryParents(visit, expanded)
                if Arc::ptr_eq(&inspection.visit, &visit) =>
            {
                inspection.parents_expanded = expanded;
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
            Action::WatchStorage(visit, enabled)
                if matches!(inspection.kind, Kind::Io)
                    && Arc::ptr_eq(&inspection.visit, &visit) =>
            {
                inspection.watch.set_running(enabled);
            }
            Action::SaveStorageHistory(visit) if Arc::ptr_eq(&inspection.visit, &visit) => {
                self.save_process_storage_history(ctx);
            }
            Action::StorageSample(ticket, result) => inspection.watch.finish(&ticket, result),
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
