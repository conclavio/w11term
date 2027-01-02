use super::{
    import::{Endpoint, Opened},
    *,
};
use crate::app::health::{recording, report::RecordedHistory, saved_logs};
use std::path::PathBuf;
use w11term::{
    diagnostic_history::Kind,
    sftp::TransferCancel,
    ssh::health::saved::{
        display,
        history::{
            RECENT_HISTORY_NAME, TIMED_RECORDING_NAME, oom, oom_bundle, oom_bundle::victims,
        },
        read_history,
    },
};

mod interval;
pub use interval::RangeNavigation;
mod logs;
pub(in crate::app::health) mod oom_budget;
mod peaks;
mod processes;
pub use processes::{SearchAction, TraceAction};
mod timeline;
pub use timeline::{ChartSource, Pick};
mod victims_view;
pub(in crate::app::health) use logs::Request as LogRequest;

const TITLE: &str = "Saved SSH Health history";
const RECORDING_TITLE: &str = "SSH Health recording";
const RECENT_TITLE: &str = "Recent SSH Health history";
const BUNDLE_TITLE: &str = "SSH OOM evidence";
const BUNDLE_JOURNAL: &str = "Open bundled kernel journal";
const VICTIMS_SECTION: usize = 1;
const PROCESSES_SECTION: usize = 2;
const SECTIONS: [&str; 8] = [
    "Inspect interval",
    "Kernel journal victims",
    "Processes at interval peaks",
    "CPU",
    "Memory",
    "Pressure stalls",
    "Network",
    "Disk I/O",
];

pub struct Loaded {
    // Analysis belongs to the immutable capture. Returning from a journal
    // renews the control visit to reject old UI events, but keeps this link.
    analysis: Arc<()>,
    source: Source,
    doc: Opened,
    cores: Arc<[u32]>,
    links: Arc<[network::InterfaceId]>,
    disks: Arc<[disk::Device]>,
    sources: timeline::Sources,
    process_review: Option<Inspection>,
    tracked_process: Option<(u32, u64)>,
    process_search: processes::Search,
    return_range: Option<IntervalReview>,
    peaks: Arc<[peaks::Jump]>,
    oom: oom::Evidence,
    bundled_journal: Option<BundledJournal>,
    original: Option<Arc<[u8]>>,
}

struct BundledJournal {
    file: Arc<oom_bundle::Journal>,
    summary: victims::Summary,
}

enum Source {
    File(PathBuf),
    Recording(Arc<RecordedHistory>),
    Bundle(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app::health) enum SourceKind {
    File,
    Recording,
    Recent,
    Bundle,
}

impl Source {
    fn kind(&self) -> SourceKind {
        match self {
            Self::File(_) => SourceKind::File,
            Self::Recording(report) if report.is_recent() => SourceKind::Recent,
            Self::Recording(_) => SourceKind::Recording,
            Self::Bundle(_) => SourceKind::Bundle,
        }
    }
}

impl SourceKind {
    fn in_memory(self) -> bool {
        matches!(self, Self::Recording | Self::Recent)
    }

    fn title(self) -> &'static str {
        match self {
            Self::File => TITLE,
            Self::Recording => RECORDING_TITLE,
            Self::Recent => RECENT_TITLE,
            Self::Bundle => BUNDLE_TITLE,
        }
    }
}

impl Loaded {
    fn interval_review(&self, inspection: Inspection) -> IntervalReview {
        IntervalReview {
            inspection,
            sources: self.sources,
            processes: self.process_review == Some(inspection),
        }
    }

    fn choose_source(&mut self, source: ChartSource) {
        self.sources
            .choose(source, &self.cores, self.links.len(), self.disks.len());
    }

    fn open(source: Source, cancel: &TransferCancel) -> anyhow::Result<Box<Self>> {
        let mut bundled_journal = None;
        let mut original = None;
        let doc = match &source {
            Source::File(path) => {
                let bytes = read_history(path)?;
                let doc = Opened::parse(&bytes)?;
                original = Some(Arc::from(bytes));
                doc
            }
            Source::Bundle(path) => {
                let (history, journal) = oom_bundle::inspect(path, cancel)?;
                let summary = victims::scan(&journal, cancel)?;
                bundled_journal = Some(BundledJournal {
                    file: Arc::new(journal),
                    summary,
                });
                Opened::from_history(history)
            }
            Source::Recording(report) => {
                let (window, sampled_at, stale) = report.chart();
                Opened {
                    endpoint: Endpoint::new(report.endpoint_parts()),
                    sampled_at,
                    stale,
                    window,
                }
            }
        };
        let slots = doc.window.measured.iter();
        let cores = unique(slots.clone().flat_map(|slot| slot.cores.keys()));
        let links = unique(slots.clone().flat_map(|slot| slot.network.keys()));
        let disks = unique(slots.flat_map(|slot| slot.block.keys()));
        let sources = timeline::Sources::busiest(&doc.window, &links, &disks);
        let peaks = peaks::catalog(&doc.window, &links, &disks);
        let oom = oom::Evidence::new(
            doc.endpoint.label(),
            doc.window.boot_id.as_deref(),
            doc.stale,
            doc.window.measured.iter().filter_map(|slot| {
                Some(oom::Sample {
                    sampled_at: slot.last_sampled_at?,
                    oom_kills_since_boot: slot.oom_kills_since_boot,
                })
            }),
        );
        Ok(Box::new(Self {
            analysis: Arc::new(()),
            source,
            doc,
            cores,
            links,
            disks,
            sources,
            process_review: None,
            tracked_process: None,
            process_search: Default::default(),
            return_range: None,
            peaks,
            oom,
            bundled_journal,
            original,
        }))
    }

    pub(in crate::app::health) fn recording(&self) -> Option<&Arc<RecordedHistory>> {
        match &self.source {
            Source::Recording(report) => Some(report),
            Source::File(_) | Source::Bundle(_) => None,
        }
    }

    pub(in crate::app::health) fn bundle_log(&self) -> Option<(PathBuf, Arc<oom_bundle::Journal>)> {
        let Source::Bundle(path) = &self.source else {
            return None;
        };
        Some((path.clone(), self.bundled_journal.as_ref()?.file.clone()))
    }

    fn evidence_history(&self) -> Option<super::super::oom::EvidenceHistory> {
        use super::super::oom::EvidenceHistory;
        match &self.source {
            Source::File(_) => self.original.clone().map(EvidenceHistory::File),
            Source::Recording(recording) => Some(EvidenceHistory::Recording(recording.clone())),
            Source::Bundle(_) => None,
        }
    }

    fn view(
        &self,
        visit: &Arc<()>,
        expanded: &[bool; SECTIONS.len()],
        inspection: Inspection,
        oom_budget: &oom_budget::Draft,
        (export_idle, connection): (bool, Option<logs::Origin>),
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let time = self
            .doc
            .sampled_at
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M:%S %:z");
        let stamp = if self.doc.stale {
            "Stale · Last sampled"
        } else {
            "Last sampled"
        };
        let (source, coverage) = match &self.source {
            Source::File(path) | Source::Bundle(path) => {
                (display(&path.to_string_lossy()), self.doc.window.coverage())
            }
            Source::Recording(report) if report.is_recent() => (
                format!("{RECENT_HISTORY_NAME} · Live sampling paused"),
                report.sample_summary(),
            ),
            Source::Recording(report) => (TIMED_RECORDING_NAME.into(), report.sample_summary()),
        };
        let info = [
            KeyedView::new("endpoint", caption(&self.doc.endpoint.label())),
            KeyedView::new("source", caption(&source)),
            KeyedView::new("sample", caption(&format!("{stamp} {time}"))),
            KeyedView::new("coverage", caption(&coverage)),
        ];
        let sections = SECTIONS
            .into_iter()
            .zip(expanded)
            .enumerate()
            .filter(|(index, _)| *index != VICTIMS_SECTION || self.bundled_journal.is_some())
            .filter(|(index, _)| {
                *index != PROCESSES_SECTION || self.source.kind() == SourceKind::Recent
            })
            .map(|(index, (name, open))| {
                let content = match (*open, index) {
                    (false, _) => View::empty(),
                    (true, 0) => {
                        interval::view(self, inspection, export_idle, (visit, connection), ctx)
                    }
                    (true, VICTIMS_SECTION) => self
                        .bundled_journal
                        .as_ref()
                        .map_or_else(View::empty, |journal| {
                            victims_view::view(&journal.summary, visit, export_idle, ctx)
                        }),
                    (true, PROCESSES_SECTION) => processes::view(self, inspection, visit, ctx),
                    (true, index) => self.section(index - 3),
                };
                let visit = visit.clone();
                KeyedView::new(
                    name,
                    Expander::new()
                        .automation_name(name)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .is_expanded(*open)
                        .on_is_expanded_changed(ctx.callback(move |open| {
                            Message::Health(Action::SavedHistoryExpanded(
                                visit.clone(),
                                index,
                                open,
                            ))
                        }))
                        .slots([
                            SlotView::new(ExpanderSlot::Header, caption(name)),
                            SlotView::new(ExpanderSlot::Content, content),
                        ]),
                )
            });
        StackPanel::new().spacing(5.0).keyed_children(
            info.into_iter()
                .chain([KeyedView::new(
                    "oom-budget",
                    oom_budget.view(&self.oom, visit, export_idle, ctx),
                )])
                .chain(sections),
        )
    }

    fn section(&self, section: usize) -> View {
        let window = self.doc.window.clone();
        match section {
            0 => StackPanel::new().spacing(4.0).children((
                self.doc.window.cpu_overview(View::empty(), None),
                chart_rows(self.cores.clone(), move |id| {
                    let name = format!("CPU {id}");
                    chart_row(&name, window.cpu_chart(&name, Some(*id), 11.0, None))
                }),
            )),
            1 => window.memory_overview(View::empty(), None),
            2 => window
                .pressure_overview(None)
                .unwrap_or_else(|| caption("No pressure readings were saved.").into()),
            3 if self.links.is_empty() => {
                caption("No comparable network readings were saved.").into()
            }
            3 => chart_rows(self.links.clone(), move |id| {
                let name = display(&String::from_utf8_lossy(&id.name));
                StackPanel::new().spacing(3.0).children((
                    caption(&link_title(id, &name)),
                    window.network_overview(id, &name, None),
                ))
            }),
            4 if self.disks.is_empty() => caption("No comparable disk readings were saved.").into(),
            4 => chart_rows(self.disks.clone(), move |id| {
                let name = display(&String::from_utf8_lossy(&id.name));
                StackPanel::new().spacing(3.0).children((
                    caption(&disk_title(id, &name)),
                    window.block_overview(id, &name, None),
                ))
            }),
            _ => View::empty(),
        }
    }
}

fn link_title(id: &network::InterfaceId, name: &str) -> String {
    format!("{name} · Interface index {}", id.index)
}

fn disk_title(id: &disk::Device, name: &str) -> String {
    let (major, minor) = id.number;
    format!("{name} · Device {major}:{minor} · Sequence {}", id.sequence)
}

fn unique<'a, T: Ord + Clone + 'a>(values: impl Iterator<Item = &'a T>) -> Arc<[T]> {
    values
        .collect::<BTreeSet<_>>()
        .into_iter()
        .cloned()
        .collect()
}

fn chart_rows<T: 'static>(rows: Arc<[T]>, view: impl Fn(&T) -> View + 'static) -> View {
    ItemsRepeater::new()
        .virtual_source(VirtualSource::new(
            rows.len() as u64,
            rows.len(),
            |index| index as u64,
            move |index| view(&rows[index]),
        ))
        .into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Inspection {
    selected: usize,
    baseline: Option<usize>,
    pub(in crate::app::health) changes_only: bool,
    pub(in crate::app::health) full_range: bool,
}

impl Inspection {
    pub(in crate::app::health) fn after_spike(original: &Window, after: &Window) -> Option<Self> {
        let baseline = after.spike_baseline(original)?;
        let selected = after
            .intervals()
            .enumerate()
            .filter_map(|(index, (_, slot))| slot.map(|_| index))
            .last()?;
        Some(Self {
            selected,
            baseline: Some(baseline),
            changes_only: false,
            full_range: false,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app::health) struct LogTimes {
    pub selected: DateTime<chrono::Utc>,
    pub baseline: Option<DateTime<chrono::Utc>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct IntervalReview {
    inspection: Inspection,
    sources: timeline::Sources,
    processes: bool,
}

pub fn review_offset(age: u64) -> String {
    match age {
        0 => "Latest interval [interval:0]".to_owned(),
        _ => format!("{age} s before latest [interval:{age}]"),
    }
}

impl IntervalReview {
    pub(in crate::app) fn includes_processes(self) -> bool {
        self.processes
    }

    #[cfg(test)]
    pub(in crate::app) fn with_processes(self) -> Self {
        Self {
            processes: true,
            ..self
        }
    }

    #[cfg(test)]
    pub(in crate::app) fn for_core(core: u32) -> Self {
        Self {
            processes: false,
            inspection: Inspection {
                selected: SLOTS - 1,
                baseline: None,
                changes_only: false,
                full_range: false,
            },
            sources: timeline::Sources {
                core: Some(core),
                link: None,
                disk: None,
                stalls: None,
            },
        }
    }

    pub(in crate::app) fn offsets(self) -> (u64, Option<u64>) {
        let age = |index: usize| (SLOTS - 1 - index) as u64 * POLL.as_secs();
        (
            age(self.inspection.selected),
            self.inspection.baseline.map(age),
        )
    }

    pub(in crate::app) fn restore_label(self) -> &'static str {
        match self.inspection.baseline {
            None => "Restore interval",
            Some(_) if self.inspection.full_range => "Restore range",
            Some(_) => "Restore comparison",
        }
    }

    pub(in crate::app) fn attachment_label(self) -> String {
        let offset = |seconds| match seconds {
            0 => "Latest".to_owned(),
            age => format!("−{age} s"),
        };
        let (age, baseline) = self.offsets();
        let selected = offset(age);
        let mut label = match baseline {
            None => format!("Attach selected interval · {selected}"),
            Some(age) if self.inspection.full_range => {
                format!("Attach full range · {} → {selected}", offset(age))
            }
            Some(age) => format!("Attach interval comparison · {} → {selected}", offset(age)),
        };
        if self.processes {
            label.push_str(" · Process rankings");
        }
        label
    }
}

#[derive(Default)]
struct Charted<'a> {
    core: Option<u32>,
    stalls: Option<timeline::Stalls>,
    link: Option<&'a network::InterfaceId>,
    disk: Option<&'a disk::Device>,
}

impl Loaded {
    fn charted(&self) -> Charted<'_> {
        Charted {
            core: self.sources.core,
            stalls: self.sources.stalls,
            link: self.sources.link.and_then(|i| self.links.get(i)),
            disk: self.sources.disk.and_then(|i| self.disks.get(i)),
        }
    }
}

pub(in crate::app::health) enum State {
    Loading(Pending),
    Ready {
        visit: Arc<()>,
        loaded: Box<Loaded>,
        expanded: [bool; SECTIONS.len()],
        inspection: Inspection,
        oom_budget: oom_budget::Draft,
        baseline_picker: Option<Arc<()>>,
        baseline_error: Option<String>,
    },
    Failed {
        visit: Arc<()>,
        kind: SourceKind,
        error: String,
    },
}

#[derive(Clone)]
pub(in crate::app::health) enum Initial {
    Peak(Peak),
    Spike(Inspection),
}

pub(in crate::app::health) struct Pending {
    initial: Option<Initial>,
    visit: Arc<()>,
    kind: SourceKind,
    cancel: TransferCancel,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl State {
    pub(in crate::app::health) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading(pending) => Some(pending.visit.clone()),
            Self::Ready {
                baseline_picker, ..
            } => baseline_picker.clone(),
            Self::Failed { .. } => None,
        }
    }

    pub(in crate::app::health) fn recording_visit(&self) -> Option<&Arc<()>> {
        match self {
            Self::Loading(pending) if pending.kind.in_memory() => Some(&pending.visit),
            Self::Failed { visit, kind, .. } if kind.in_memory() => Some(visit),
            Self::Ready { visit, loaded, .. } if loaded.source.kind().in_memory() => Some(visit),
            _ => None,
        }
    }

    pub(in crate::app::health) fn title(&self) -> &'static str {
        match self {
            Self::Loading(pending) => pending.kind.title(),
            Self::Ready { loaded, .. } => loaded.source.kind().title(),
            Self::Failed { kind, .. } => kind.title(),
        }
    }

    pub(in crate::app::health) fn view(
        &self,
        export_idle: bool,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let mut action = None;
        let content = match self {
            Self::Loading(pending) => match pending.kind {
                SourceKind::Recording => caption("Opening SSH Health recording…").into(),
                SourceKind::Recent => caption("Preparing recent SSH Health history…").into(),
                SourceKind::File => caption("Opening saved SSH Health history…").into(),
                SourceKind::Bundle => caption("Verifying SSH OOM evidence…").into(),
            },
            Self::Ready {
                visit,
                loaded,
                expanded,
                inspection,
                oom_budget,
                baseline_picker,
                baseline_error,
            } => {
                let enabled = export_idle && baseline_picker.is_none();
                let source = enabled
                    .then(|| logs::Origin::resolve(app, loaded))
                    .flatten();
                let body = loaded.view(
                    visit,
                    expanded,
                    *inspection,
                    oom_budget,
                    (enabled, source),
                    ctx,
                );
                if let Some(report) = loaded.recording() {
                    let compare = visit.clone();
                    let save = visit.clone();
                    action = Some(
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .children((
                                saved::comparison_button(
                                    history_comparison::COMPARE_RECORDING,
                                    "\u{e8ab}",
                                    enabled,
                                    ctx.callback(move |_| {
                                        history_comparison::message(
                                            history_comparison::Action::ChooseRecordingBaseline(
                                                compare.clone(),
                                            ),
                                        )
                                    }),
                                ),
                                saved::comparison_button(
                                    if report.is_recent() {
                                        super::super::report::SAVE_HISTORY
                                    } else {
                                        recording::SAVE
                                    },
                                    "\u{e74e}",
                                    enabled,
                                    ctx.callback(move |_| {
                                        recording::message(recording::Action::SaveInspection(
                                            save.clone(),
                                        ))
                                    }),
                                ),
                            )),
                    );
                } else if loaded.bundled_journal.is_some() {
                    let visit = visit.clone();
                    action = Some(saved::comparison_button(
                        BUNDLE_JOURNAL,
                        "\u{e7c3}",
                        enabled,
                        ctx.callback(move |_| {
                            Message::Health(Action::OpenOomBundleJournal(visit.clone(), None))
                        }),
                    ));
                }
                StackPanel::new().spacing(5.0).keyed_children(
                    baseline_error
                        .iter()
                        .map(|error| KeyedView::new("baseline-error", caption(error)))
                        .chain([KeyedView::new("history", body)]),
                )
            }
            Self::Failed { error, .. } => caption(&display(error)).into(),
        };
        let back = self.recording_visit().map(|visit| {
            let visit = visit.clone();
            (
                "Return to SSH Health",
                ctx.callback(move |_| {
                    recording::message(recording::Action::ReturnFromInspection(visit.clone()))
                }),
            )
        });
        let close = match self.title() {
            RECORDING_TITLE => "Close SSH Health recording",
            RECENT_TITLE => "Close recent SSH Health history",
            BUNDLE_TITLE => "Close SSH OOM evidence",
            _ => "Close saved SSH Health history",
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        self.title(),
                        close,
                        ctx.callback(|_| Message::Health(Action::Close)),
                        action,
                        back,
                        ctx,
                    )),
                Border::new()
                    .grid_row(1)
                    .padding(Thickness::new(10.0, 0.0, 10.0, 10.0))
                    .content(ScrollViewer::new().content(content)),
            ))
    }
}

impl TerminalApp {
    pub(in crate::app) fn open_saved_health_history(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        self.load_health_history(Source::File(path), None, ctx);
    }

    pub(in crate::app::health) fn open_recorded_health_history(
        &mut self,
        report: Arc<RecordedHistory>,
        initial: Option<Initial>,
        ctx: &ComponentContext<Self>,
    ) {
        self.load_health_history(Source::Recording(report), initial, ctx);
    }

    pub(in crate::app) fn open_oom_evidence(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        self.load_health_history(Source::Bundle(path), None, ctx);
    }

    fn load_health_history(
        &mut self,
        source: Source,
        initial: Option<Initial>,
        ctx: &ComponentContext<Self>,
    ) {
        let ticket = Arc::new(());
        let cancel = TransferCancel::default();
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::History(State::Loading(Pending {
            initial,
            visit: ticket.clone(),
            kind: source.kind(),
            cancel: cancel.clone(),
        })));
        let rejected = Message::Health(Action::SavedHistoryLoaded(
            ticket.clone(),
            Err("SSH Health history worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() || cancel.is_cancelled() {
                    Ok(None)
                } else {
                    Loaded::open(source, &cancel)
                        .map(Some)
                        .map_err(|error| format!("{error:#}"))
                };
                Message::Health(Action::SavedHistoryLoaded(ticket, result))
            },
            rejected,
        );
    }

    pub(in crate::app::health) fn health_history_loaded(
        &mut self,
        ticket: Arc<()>,
        result: Result<Option<Box<Loaded>>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        self.diagnostic_control.finish(&ticket, &result);
        let Some(saved::ViewState::History(State::Loading(pending))) = &self.health.saved else {
            return;
        };
        if !Arc::ptr_eq(&pending.visit, &ticket) {
            return;
        }
        let kind = pending.kind;
        let (peak, comparison) = match pending.initial.clone() {
            Some(Initial::Peak(peak)) => (Some(peak), None),
            Some(Initial::Spike(comparison)) => (None, Some(comparison)),
            None => (None, None),
        };
        let state = match result {
            Ok(Some(mut loaded)) => {
                match &loaded.source {
                    Source::File(path) => {
                        self.remember_diagnostic(Kind::HealthHistory, [path.clone()], ctx)
                    }
                    Source::Bundle(path) => {
                        self.remember_diagnostic(Kind::HealthOomEvidence, [path.clone()], ctx)
                    }
                    Source::Recording(_) => {}
                }
                let mut expanded = [false; SECTIONS.len()];
                expanded[0] = kind == SourceKind::Recent;
                let mut selected = loaded
                    .bundled_journal
                    .as_ref()
                    .map_or(SLOTS - 1, |journal| {
                        expanded[0] = true;
                        SLOTS
                            - 1
                            - (journal.file.seconds_before_latest_interval / POLL.as_secs())
                                as usize
                    });
                if let Some(peak) = peak {
                    selected = peak.interval;
                    match peak.target {
                        live::Target::Cpu(core) => loaded.choose_source(ChartSource::Core(core)),
                        live::Target::Memory => {}
                        live::Target::Pressure(metric) => loaded.choose_source(
                            ChartSource::Stalls(Some(timeline::Stalls::from_metric(metric))),
                        ),
                        live::Target::Network { id, .. } => {
                            if let Ok(index) = loaded.links.binary_search(&id) {
                                loaded.choose_source(ChartSource::Network(index));
                            }
                        }
                        live::Target::Disk(id) => {
                            if let Ok(index) = loaded.disks.binary_search(&id) {
                                loaded.choose_source(ChartSource::Disk(index));
                            }
                        }
                    }
                }
                State::Ready {
                    visit: ticket,
                    loaded,
                    expanded,
                    inspection: comparison.unwrap_or(Inspection {
                        selected,
                        baseline: None,
                        changes_only: false,
                        full_range: false,
                    }),
                    oom_budget: oom_budget::Draft::default(),
                    baseline_picker: None,
                    baseline_error: None,
                }
            }
            Ok(None) => State::Failed {
                visit: ticket,
                kind,
                error: format!("Opening {} was canceled.", kind.title()),
            },
            Err(error) => State::Failed {
                visit: ticket,
                kind,
                error,
            },
        };
        self.health.saved = Some(saved::ViewState::History(state));
    }

    pub(in crate::app::health) fn expand_saved_health_history(
        &mut self,
        visit: &Arc<()>,
        section: usize,
        open: bool,
    ) {
        if let Some(saved::ViewState::History(State::Ready {
            visit: current,
            expanded,
            ..
        })) = &mut self.health.saved
            && Arc::ptr_eq(current, visit)
            && let Some(flag) = expanded.get_mut(section)
        {
            *flag = open;
        }
    }

    pub(in crate::app::health) fn jump_to_saved_health_peak(
        &mut self,
        visit: &Arc<()>,
        index: usize,
    ) {
        if let Some(saved::ViewState::History(State::Ready {
            visit: current,
            loaded,
            inspection,
            expanded,
            ..
        })) = &mut self.health.saved
            && Arc::ptr_eq(current, visit)
            && expanded[0]
            && let Some(peak) = loaded.peaks.get(index)
        {
            // Resolve the interval and the device together from this frozen
            // catalog. Neither a sample click nor a host peak switches devices.
            inspection.selected = peak.interval;
            if let Some(source) = peak.source {
                loaded.choose_source(source);
            }
        }
    }

    pub(in crate::app::health) fn select_saved_history_source(
        &mut self,
        visit: &Arc<()>,
        source: ChartSource,
    ) {
        if let Some(saved::ViewState::History(State::Ready {
            visit: current,
            loaded,
            expanded,
            ..
        })) = &mut self.health.saved
            && Arc::ptr_eq(current, visit)
            && expanded[0]
        {
            loaded.choose_source(source);
        }
    }

    pub(in crate::app::health) fn select_saved_health_interval(
        &mut self,
        visit: &Arc<()>,
        pick: Pick,
    ) {
        if let Some(saved::ViewState::History(State::Ready {
            visit: current,
            inspection,
            loaded,
            expanded,
            ..
        })) = &mut self.health.saved
            && Arc::ptr_eq(current, visit)
            && expanded[0]
            && pick.index < SLOTS
        {
            if let Some(id) = pick.core {
                if !loaded.sources.shows_core(&loaded.cores, id) {
                    return;
                }
                loaded.choose_source(ChartSource::Core(Some(id)));
            }
            pick.apply(inspection);
            if inspection.baseline.is_some() {
                loaded.return_range = None;
            }
        }
    }

    pub(in crate::app::health) fn interval_log_times(&self) -> Option<LogTimes> {
        let saved::ViewState::History(State::Ready {
            loaded, inspection, ..
        }) = self.health.log_inspection.as_ref()?
        else {
            return None;
        };
        let at = |index| {
            Some(
                loaded
                    .doc
                    .window
                    .intervals()
                    .nth(index)?
                    .1?
                    .last_sampled_at?
                    .to_utc(),
            )
        };
        let selected = at(inspection.selected)?;
        let baseline = inspection
            .baseline
            .and_then(at)
            .filter(|&time| time != selected);
        Some(LogTimes { selected, baseline })
    }

    pub(in crate::app) fn interval_log_anchor(&self) -> Option<(DateTime<chrono::Utc>, u64)> {
        let saved::ViewState::History(State::Ready {
            loaded, inspection, ..
        }) = self.health.log_inspection.as_ref()?
        else {
            return None;
        };
        let (age, slot) = loaded.doc.window.intervals().nth(inspection.selected)?;
        Some((slot?.last_sampled_at?.to_utc(), age))
    }

    pub(in crate::app) fn owns_interval_log(&self, expected: &Arc<()>) -> bool {
        self.health.open
            && self.health.saved.is_none()
            && matches!(
                &self.health.log_inspection,
                Some(saved::ViewState::History(State::Ready { loaded, .. }))
                    if Arc::ptr_eq(&loaded.analysis, expected)
            )
    }

    pub(in crate::app) fn health_citation(
        &self,
        expected: &Arc<()>,
        age: u64,
    ) -> Option<(usize, String)> {
        let Some(saved::ViewState::History(State::Ready {
            loaded,
            baseline_picker: None,
            ..
        })) = &self.health.saved
        else {
            return None;
        };
        if !self.health.open || !Arc::ptr_eq(&loaded.analysis, expected) {
            return None;
        }
        let (index, (_, slot)) = loaded
            .doc
            .window
            .intervals()
            .enumerate()
            .find(|(_, (offset, _))| *offset == age)?;
        Some((index, interval::interval_label(age, slot?.last_sampled_at)))
    }

    pub(in crate::app) fn show_health_review(
        &mut self,
        expected: &Arc<()>,
        reviewed: IntervalReview,
        citation: Option<u64>,
    ) {
        // The selectors index the immutable catalog of this exact visit.
        let age = citation.unwrap_or_else(|| reviewed.offsets().0);
        if let Some((index, _)) = self.health_citation(expected, age)
            && let Some(saved::ViewState::History(State::Ready {
                loaded,
                expanded,
                inspection,
                ..
            })) = &mut self.health.saved
        {
            expanded[0] = true;
            if citation.is_some() {
                // Following a citation keeps the current pin and filters.
                inspection.selected = index;
            } else {
                *inspection = reviewed.inspection;
                loaded.process_review = reviewed.processes.then_some(*inspection);
                loaded.return_range = None;
            }
            loaded.sources = reviewed.sources;
        }
    }

    fn reviewable_history(&self, expected: &Arc<()>) -> Option<(&Loaded, IntervalReview)> {
        let Some(saved::ViewState::History(State::Ready {
            loaded,
            expanded,
            inspection,
            baseline_picker: None,
            ..
        })) = &self.health.saved
        else {
            return None;
        };
        if !self.health.open
            || self.export.pending.is_some()
            || !Arc::ptr_eq(&loaded.analysis, expected)
            || !expanded[0]
            || loaded
                .doc
                .window
                .intervals()
                .nth(inspection.selected)?
                .1
                .is_none()
        {
            return None;
        }
        Some((loaded, loaded.interval_review(*inspection)))
    }

    pub(in crate::app) fn selected_health_interval(
        &self,
        expected: &Arc<()>,
    ) -> Option<IntervalReview> {
        self.reviewable_history(expected).map(|(_, review)| review)
    }

    pub(in crate::app) fn health_interval_evidence(
        &self,
        expected: &Arc<()>,
        offered: IntervalReview,
    ) -> Option<String> {
        let (loaded, current) = self.reviewable_history(expected)?;
        if offered != current {
            return None;
        }
        let mut text = interval::review_evidence(
            &loaded.doc.window,
            current.inspection,
            loaded.doc.stale,
            loaded.charted(),
        )?;
        if current.processes {
            processes::append_review(&mut text, &loaded.doc.window, current.inspection);
        }
        Some(text)
    }

    pub(in crate::app::health) fn toggle_process_review(
        &mut self,
        visit: &Arc<()>,
        offered: IntervalReview,
        enabled: bool,
    ) {
        if let Some(saved::ViewState::History(State::Ready {
            visit: current,
            loaded,
            inspection,
            expanded,
            baseline_picker: None,
            ..
        })) = &mut self.health.saved
            && Arc::ptr_eq(current, visit)
            && expanded[0]
            && loaded.interval_review(*inspection) == offered
            && processes::available(loaded, *inspection)
        {
            loaded.process_review = enabled.then_some(*inspection);
        }
    }

    pub(in crate::app::health) fn review_saved_health_interval(
        &mut self,
        expected: &Arc<()>,
        offered: IntervalReview,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some(saved::ViewState::History(State::Ready { visit, loaded, .. })) =
            &self.health.saved
            && Arc::ptr_eq(visit, expected)
            && let Some(text) = self.health_interval_evidence(&loaded.analysis, offered)
        {
            let analysis = loaded.analysis.clone();
            self.review_health_interval_with_openrouter(&analysis, offered, text, ctx);
        }
    }

    pub(in crate::app::health) fn compare_saved_health_intervals(
        &mut self,
        visit: &Arc<()>,
        selected: usize,
        other: usize,
    ) {
        if let Some(saved::ViewState::History(State::Ready {
            visit: current,
            loaded,
            inspection,
            expanded,
            ..
        })) = &mut self.health.saved
            && Arc::ptr_eq(current, visit)
            && expanded[0]
            && inspection.compare_readings(selected, other, |index| {
                loaded
                    .doc
                    .window
                    .intervals()
                    .nth(index)
                    .is_some_and(|(_, slot)| slot.is_some())
            })
        {
            loaded.return_range = None;
        }
    }

    pub(in crate::app::health) fn toggle_saved_health_baseline(&mut self, visit: &Arc<()>) {
        if let Some(saved::ViewState::History(State::Ready {
            visit: current,
            loaded,
            inspection,
            ..
        })) = &mut self.health.saved
            && Arc::ptr_eq(current, visit)
        {
            loaded.return_range = None;
            inspection.changes_only = false;
            inspection.full_range = false;
            inspection.baseline = if inspection.baseline.is_none()
                && loaded
                    .doc
                    .window
                    .intervals()
                    .nth(inspection.selected)
                    .is_some_and(|(_, slot)| slot.is_some())
            {
                Some(inspection.selected)
            } else {
                None
            };
        }
    }

    pub(in crate::app::health) fn set_saved_history_filter(
        &mut self,
        visit: &Arc<()>,
        update: impl FnOnce(&mut Inspection),
    ) {
        if let Some(saved::ViewState::History(State::Ready {
            visit: current,
            inspection,
            ..
        })) = &mut self.health.saved
            && Arc::ptr_eq(current, visit)
            && inspection.baseline.is_some()
        {
            update(inspection);
        }
    }

    pub(in crate::app::health) fn export_saved_health_intervals(
        &mut self,
        visit: &Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(saved::ViewState::History(State::Ready {
            visit: current,
            loaded,
            inspection,
            ..
        })) = &self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(current, visit) {
            return;
        }
        let Some(report) = interval::Report::freeze(loaded, *inspection) else {
            return;
        };
        self.begin_text_export(
            text_export::Subject::SshHealthIntervalComparison,
            move |file| report.write(std::io::BufWriter::new(file)),
            ctx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spike_inspection_selects_the_last_sample_preserving_gaps_and_endpoint_order() {
        let mut history = History::default();
        let start = Instant::now();
        history.advance(start, 100);
        history.add(Some(99), std::iter::empty(), MemoryUsage::default());
        let original = history.window();
        assert!(Inspection::after_spike(&original, &original).is_none());
        history.advance(start + POLL * 3, 115);
        history.add(Some(10), std::iter::empty(), MemoryUsage::default());
        let comparison = Inspection::after_spike(&original, &history.window()).unwrap();
        assert_eq!(comparison.baseline, Some(SLOTS - 4));
        assert_eq!(comparison.selected, SLOTS - 1);
        assert!(!comparison.full_range && !comparison.changes_only);
        history.advance(start + POLL * 4, 120);
        let partial = Inspection::after_spike(&original, &history.window()).unwrap();
        assert_eq!(partial.baseline, Some(SLOTS - 5));
        assert_eq!(partial.selected, SLOTS - 2);
    }
}
