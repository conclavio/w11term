use super::{import::Opened, *};
use std::path::PathBuf;
use w11term::{diagnostic_history::Kind, ssh::health::saved::display};

mod interval;
mod peaks;

pub(in crate::app::health) const TITLE: &str = "Saved SSH Health history";
const SECTIONS: [&str; 6] = [
    "Inspect interval",
    "CPU",
    "Memory",
    "Pressure stalls",
    "Network",
    "Disk I/O",
];

pub struct Loaded {
    path: PathBuf,
    doc: Opened,
    cores: Arc<[u32]>,
    links: Arc<[network::InterfaceId]>,
    disks: Arc<[disk::Device]>,
    peaks: Arc<[peaks::Jump]>,
}

impl Loaded {
    fn open(path: PathBuf) -> anyhow::Result<Box<Self>> {
        let doc = Opened::open(&path)?;
        let slots = doc.window.measured.iter();
        let cores = unique(slots.clone().flat_map(|slot| slot.cores.keys()));
        let links = unique(slots.clone().flat_map(|slot| slot.network.keys()));
        let disks = unique(slots.flat_map(|slot| slot.block.keys()));
        let peaks = peaks::catalog(&doc.window);
        Ok(Box::new(Self {
            path,
            doc,
            cores,
            links,
            disks,
            peaks,
        }))
    }

    fn view(
        &self,
        visit: &Arc<()>,
        expanded: &[bool; SECTIONS.len()],
        inspection: Inspection,
        export_idle: bool,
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
        let info = [
            KeyedView::new("endpoint", caption(&self.doc.endpoint)),
            KeyedView::new("file", caption(&display(&self.path.to_string_lossy()))),
            KeyedView::new("sample", caption(&format!("{stamp} {time}"))),
            KeyedView::new(
                "coverage",
                caption(&format!(
                    "{} of {SLOTS} sampled intervals · {} seconds each",
                    self.doc.window.measured.len(),
                    POLL.as_secs()
                )),
            ),
        ];
        let sections =
            SECTIONS
                .into_iter()
                .zip(expanded)
                .enumerate()
                .map(|(index, (name, open))| {
                    let content = match (*open, index) {
                        (false, _) => View::empty(),
                        (true, 0) => interval::view(
                            &self.doc.window,
                            inspection,
                            &self.peaks,
                            export_idle,
                            visit,
                            ctx,
                        ),
                        (true, index) => self.section(index - 1),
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
        StackPanel::new()
            .spacing(5.0)
            .keyed_children(info.into_iter().chain(sections))
    }

    fn section(&self, section: usize) -> View {
        let window = self.doc.window.clone();
        match section {
            0 => StackPanel::new().spacing(4.0).children((
                self.doc.window.cpu_overview(),
                chart_rows(self.cores.clone(), move |id| {
                    let name = format!("CPU {id}");
                    chart_row(&name, window.cpu_chart(&name, Some(*id), 11.0))
                }),
            )),
            1 => window.memory_overview(),
            2 => window
                .pressure_overview()
                .unwrap_or_else(|| caption("No pressure readings were saved.").into()),
            3 if self.links.is_empty() => {
                caption("No comparable network readings were saved.").into()
            }
            3 => chart_rows(self.links.clone(), move |id| {
                let name = display(&String::from_utf8_lossy(&id.name));
                StackPanel::new().spacing(3.0).children((
                    caption(&link_title(id, &name)),
                    window.network_overview(id, &name),
                ))
            }),
            4 if self.disks.is_empty() => caption("No comparable disk readings were saved.").into(),
            4 => chart_rows(self.disks.clone(), move |id| {
                let name = display(&String::from_utf8_lossy(&id.name));
                StackPanel::new().spacing(3.0).children((
                    caption(&disk_title(id, &name)),
                    window.block_overview(id, &name),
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

#[derive(Clone, Copy)]
pub(in crate::app::health) struct Inspection {
    selected: usize,
    baseline: Option<usize>,
    changes_only: bool,
}

pub(in crate::app::health) enum State {
    Loading(Arc<()>),
    Ready {
        visit: Arc<()>,
        loaded: Box<Loaded>,
        expanded: [bool; SECTIONS.len()],
        inspection: Inspection,
    },
    Failed(String),
}

impl State {
    pub(in crate::app::health) fn pending(&self) -> Option<Arc<()>> {
        if let Self::Loading(ticket) = self {
            Some(ticket.clone())
        } else {
            None
        }
    }

    pub(in crate::app::health) fn view(
        &self,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let content = match self {
            Self::Loading(_) => caption("Opening saved SSH Health history…").into(),
            Self::Ready {
                visit,
                loaded,
                expanded,
                inspection,
            } => loaded.view(visit, expanded, *inspection, export_idle, ctx),
            Self::Failed(error) => caption(&display(error)).into(),
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        TITLE,
                        "Close saved SSH Health history",
                        ctx.callback(|_| Message::Health(Action::Close)),
                        None,
                        None,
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
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::History(State::Loading(ticket.clone())));
        let rejected = Message::Health(Action::SavedHistoryLoaded(
            ticket.clone(),
            Err("SSH Health history worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    Loaded::open(path)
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
        if !matches!(&self.health.saved, Some(saved::ViewState::History(State::Loading(pending))) if Arc::ptr_eq(pending, &ticket))
        {
            return;
        }
        let state = match result {
            Ok(Some(loaded)) => {
                self.remember_diagnostic(Kind::HealthHistory, [loaded.path.clone()], ctx);
                State::Ready {
                    visit: ticket,
                    loaded,
                    expanded: [false; SECTIONS.len()],
                    inspection: Inspection {
                        selected: SLOTS - 1,
                        baseline: None,
                        changes_only: false,
                    },
                }
            }
            Ok(None) => State::Failed("Opening saved SSH Health history was canceled.".into()),
            Err(error) => State::Failed(error),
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

    pub(in crate::app::health) fn select_saved_health_interval(
        &mut self,
        visit: &Arc<()>,
        index: usize,
    ) {
        if let Some(saved::ViewState::History(State::Ready {
            visit: current,
            inspection,
            ..
        })) = &mut self.health.saved
            && Arc::ptr_eq(current, visit)
            && index < SLOTS
        {
            inspection.selected = index;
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
            inspection.changes_only = false;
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

    pub(in crate::app::health) fn filter_saved_health_intervals(
        &mut self,
        visit: &Arc<()>,
        enabled: bool,
    ) {
        if let Some(saved::ViewState::History(State::Ready {
            visit: current,
            inspection,
            ..
        })) = &mut self.health.saved
            && Arc::ptr_eq(current, visit)
            && inspection.baseline.is_some()
        {
            inspection.changes_only = enabled;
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
