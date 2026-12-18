use self::windows::{Edit, Preset, Side, Window};
use super::*;
use chrono::{DateTime, Utc};

mod catalog;
mod windows;

pub(super) struct Picker {
    pub visit: Arc<()>,
    pub unit: ServiceUnit,
    pub requested: bool,
    pub error: Option<String>,
    pub severity: JournalSeverity,
    current: Option<InvocationId>,
    list: Option<ServiceRunList>,
    selected: [Option<InvocationId>; 2],
    peer: Option<Box<Peer>>,
    windows: [Window; 2],
}

#[derive(Clone)]
pub struct PeerChoice {
    connection: Connection,
    label: String,
}

struct Peer {
    choice: PeerChoice,
    unit: String,
    requested: Option<ServiceUnit>,
    result: Option<Result<ServiceRunList, String>>,
    selected: Option<InvocationId>,
    catalog: catalog::Catalog,
}

pub(super) struct ComparisonSelection {
    pub runs: [(ServiceUnit, InvocationId, Option<LogRange>); 2],
    pub peer: Option<Connection>,
    pub severity: JournalSeverity,
}

pub enum Change {
    Run(Side, InvocationId),
    Severity(JournalSeverity),
    Peer(Option<PeerChoice>),
    Unit(String),
    LoadPeer(PeerChoice),
    FindPeerServices(PeerChoice),
    Catalog(catalog::Update),
    Window(Side, Edit),
    MatchWindows(Preset),
}

impl Peer {
    fn list(&self) -> Option<&ServiceRunList> {
        self.result.as_ref()?.as_ref().ok()
    }

    fn use_connection(&mut self, choice: PeerChoice) {
        if self.choice.connection != choice.connection {
            self.catalog = catalog::Catalog::default();
            self.clear_runs();
        }
        self.choice = choice;
    }

    fn clear_runs(&mut self) {
        self.requested = None;
        self.result = None;
        self.selected = None;
    }

    fn load(&mut self, choice: PeerChoice, unit: ServiceUnit) {
        self.use_connection(choice);
        self.clear_runs();
        self.requested = Some(unit);
    }
}

impl TerminalApp {
    fn service_run_peers(&self) -> Vec<PeerChoice> {
        let Some(source) = self.health.connection else {
            return Vec::new();
        };
        self.tabs
            .entries()
            .iter()
            .filter_map(|entry| {
                let Page::Terminal(live) = &entry.value.page else {
                    return None;
                };
                let session = &live.session;
                let pane = session.pane_id;
                if pane == source.pane {
                    return None;
                }
                let generation = session.health_connection_generation()?;
                let link = session.ssh_connection_at(generation)?;
                let (host, user, port, _) = link.verified_endpoint();
                let endpoint = diagnostics::ssh_endpoint(user, host, port);
                Some(PeerChoice {
                    connection: Connection { pane, generation },
                    label: format!("{endpoint} · Pane {pane}"),
                })
            })
            .collect()
    }

    pub(super) fn service_run_peer_target(&self, peer: Connection) -> anyhow::Result<Target> {
        self.history_log_session(peer.pane, peer.generation)
            .context("The After SSH pane closed or reconnected. Load its service runs again.")?
            .health_target(peer.generation)
    }
}

impl Picker {
    pub fn new(unit: ServiceUnit, current: Option<InvocationId>) -> Self {
        Self {
            visit: Arc::new(()),
            unit,
            current,
            requested: true,
            error: None,
            severity: JournalSeverity::default(),
            list: None,
            selected: [None, None],
            peer: None,
            windows: Default::default(),
        }
    }

    pub fn loaded(&mut self, list: ServiceRunList) {
        let previous = self.selected.clone();
        if self.list.as_ref().is_none_or(|old| old.runs.len() < 2)
            && let Some(latest) = list.runs.first()
        {
            self.selected = [
                Some(list.runs.get(1).unwrap_or(latest).id.clone()),
                Some(latest.id.clone()),
            ];
        }
        self.list = Some(list);
        self.selected = self
            .selected
            .each_ref()
            .map(|id| id.as_ref().filter(|id| self.contains(id)).cloned());
        for side in Side::BOTH {
            if (side == Side::Before || self.peer.is_none())
                && previous[side.index()] != self.selected[side.index()]
            {
                self.windows[side.index()] = Window::default();
            }
        }
        self.error = None;
    }

    pub fn contains(&self, id: &InvocationId) -> bool {
        self.list
            .as_ref()
            .is_some_and(|list| list.runs.iter().any(|run| run.id == *id))
    }

    pub fn change(&mut self, change: Change) {
        if self.requested || (self.editing_window() && !matches!(change, Change::Window(..))) {
            return;
        }
        match change {
            Change::Run(Side::After, id) if let Some(peer) = &mut self.peer => {
                if peer.selected.as_ref() != Some(&id)
                    && peer
                        .list()
                        .is_some_and(|list| list.runs.iter().any(|run| run.id == id))
                {
                    peer.selected = Some(id);
                    self.windows[Side::After.index()] = Window::default();
                }
            }
            Change::Run(side, id)
                if self.selected[side.index()].as_ref() != Some(&id) && self.contains(&id) =>
            {
                self.selected[side.index()] = Some(id);
                self.windows[side.index()] = Window::default();
            }
            Change::Severity(severity) => self.severity = severity,
            Change::Peer(choice) => {
                if self.peer.as_ref().map(|peer| peer.choice.connection)
                    != choice.as_ref().map(|choice| choice.connection)
                {
                    self.windows[Side::After.index()] = Window::default();
                    self.peer = choice.map(|choice| {
                        Box::new(Peer {
                            choice,
                            unit: self.unit.name().into(),
                            requested: Some(self.unit.clone()),
                            result: None,
                            selected: None,
                            catalog: catalog::Catalog::default(),
                        })
                    });
                }
            }
            Change::Unit(unit)
                if let Some(peer) = &mut self.peer
                    && peer.unit != unit =>
            {
                peer.unit = unit;
                peer.clear_runs();
                self.windows[Side::After.index()] = Window::default();
            }
            Change::LoadPeer(choice)
                if let Some(peer) = &mut self.peer
                    && choice.connection.pane == peer.choice.connection.pane
                    && let Ok(unit) = ServiceUnit::parse_instance(peer.unit.trim()) =>
            {
                peer.load(choice, unit);
                self.windows[Side::After.index()] = Window::default();
            }
            Change::FindPeerServices(choice)
                if let Some(peer) = &mut self.peer
                    && choice.connection.pane == peer.choice.connection.pane =>
            {
                if peer.choice.connection != choice.connection {
                    self.windows[Side::After.index()] = Window::default();
                }
                peer.use_connection(choice);
                peer.catalog.request();
            }
            Change::Catalog(catalog::Update { connection, edit })
                if let Some(peer) = &mut self.peer
                    && connection == peer.choice.connection =>
            {
                if let Some(unit) = peer.catalog.edit(edit) {
                    peer.unit = unit.name().into();
                    peer.load(peer.choice.clone(), unit);
                    self.windows[Side::After.index()] = Window::default();
                }
            }
            Change::Window(side, edit) => self.edit_window(side, edit),
            Change::MatchWindows(preset) => {
                if let Some(ranges) = self.matched_ranges(preset) {
                    for (window, range) in self.windows.iter_mut().zip(ranges) {
                        window.set_range(range);
                    }
                }
            }
            Change::Unit(_)
            | Change::LoadPeer(_)
            | Change::FindPeerServices(_)
            | Change::Catalog(..) => {}
            Change::Run(..) => {}
        }
    }

    fn choices(&self, side: Side) -> (Option<&ServiceRunList>, Option<&InvocationId>) {
        match (side, &self.peer) {
            (Side::After, Some(peer)) => (peer.list(), peer.selected.as_ref()),
            _ => (self.list.as_ref(), self.selected[side.index()].as_ref()),
        }
    }

    fn observed_span(&self, side: Side) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
        let (list, selected) = self.choices(side);
        let run = list?.runs.iter().find(|run| Some(&run.id) == selected)?;
        Some((run.first, run.last))
    }

    fn matched_ranges(&self, preset: Preset) -> Option<[LogRange; 2]> {
        if self.peer.is_none() && self.selected[0] == self.selected[1] {
            return None;
        }
        let range = |side| {
            let (first, _) = self.observed_span(side)?;
            preset.range(first)
        };
        Some([range(Side::Before)?, range(Side::After)?])
    }

    pub(super) fn editing_window(&self) -> bool {
        self.windows.iter().any(Window::editing)
    }

    fn edit_window(&mut self, side: Side, edit: Edit) {
        if self.editing_window() && !self.windows[side.index()].editing() {
            return;
        }
        let mut initial = None;
        if matches!(edit, Edit::Open) {
            let Some((first, last)) = self.observed_span(side) else {
                return;
            };
            initial = DateTime::from_timestamp(first.timestamp(), 0)
                .zip(DateTime::from_timestamp(last.timestamp() + 1, 0))
                .and_then(|(from, until)| LogRange::new(from, until).ok());
        }
        self.windows[side.index()].update(edit, initial);
    }

    pub fn next_request(&mut self) -> Option<Request> {
        if std::mem::take(&mut self.requested) {
            return Some(Request::ServiceRuns(self.unit.clone()));
        }
        let peer = self.peer.as_mut()?;
        if peer.catalog.start() {
            return Some(Request::PeerServices(peer.choice.connection));
        }
        Some(Request::PeerServiceRuns(
            peer.choice.connection,
            peer.requested.take()?,
        ))
    }

    pub fn finish_peer_services(&mut self, connection: Connection, result: Result<Data, String>) {
        if let Some(peer) = &mut self.peer
            && peer.choice.connection == connection
        {
            peer.catalog.finish(result);
        }
    }

    pub fn has_peer_service_filter(&self, app: &TerminalApp) -> bool {
        self.peer.as_ref().is_some_and(|peer| {
            let Connection { pane, generation } = peer.choice.connection;
            peer.catalog.has_filter() && app.history_log_session(pane, generation).is_some()
        })
    }

    pub fn finish_peer(
        &mut self,
        connection: Connection,
        unit: &ServiceUnit,
        result: Result<Data, String>,
    ) {
        let Some(peer) = &mut self.peer else { return };
        if peer.choice.connection != connection || peer.unit.trim() != unit.name() {
            return;
        }
        match result {
            Ok(Data::ServiceRuns(list)) => {
                peer.selected = list.runs.first().map(|run| run.id.clone());
                peer.result = Some(Ok(list));
            }
            Err(error) => peer.result = Some(Err(error)),
            _ => {}
        }
    }

    pub fn comparison(&self) -> Option<ComparisonSelection> {
        if self.requested || self.editing_window() {
            return None;
        }
        let [before_window, after_window] = self.windows.each_ref().map(Window::range);
        let before = self.selected[0].as_ref().filter(|id| self.contains(id))?;
        let (unit, after, peer) = if let Some(peer) = &self.peer {
            (
                ServiceUnit::parse_instance(peer.unit.trim()).ok()?,
                peer.selected.as_ref()?,
                Some(peer.choice.connection),
            )
        } else {
            let after = self.selected[1].as_ref()?;
            if (before == after && before_window == after_window) || !self.contains(after) {
                return None;
            }
            (self.unit.clone(), after, None)
        };
        Some(ComparisonSelection {
            runs: [
                (self.unit.clone(), before.clone(), before_window),
                (unit, after.clone(), after_window),
            ],
            peer,
            severity: self.severity,
        })
    }

    pub fn fields(
        &self,
        visit: &Arc<()>,
        pending: Option<&Request>,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let mut body = Vec::new();
        let reading_local = self.requested || matches!(pending, Some(Request::ServiceRuns(_)));
        let reading_peer = matches!(pending, Some(Request::PeerServiceRuns(..)))
            || self
                .peer
                .as_ref()
                .is_some_and(|peer| peer.requested.is_some());
        if reading_local {
            body.push(KeyedView::new("loading", caption("Reading service runs…")));
        }
        if let Some(error) = &self.error {
            let error = diagnostics::safe_text(error);
            let label = if self.list.is_some() {
                format!("Previous result · {error}")
            } else {
                error
            };
            body.push(KeyedView::new("error", caption(&label)));
        }
        let Some(list) = &self.list else { return body };
        if let Some(records) = list.scanned_records {
            body.push(KeyedView::new(
                "record-scope",
                caption(&format!(
                    "Times observed in the latest {records} journal records"
                )),
            ));
        }
        if list.limited {
            body.push(KeyedView::new(
                "limited",
                caption("Earlier service runs may be available in the journal"),
            ));
        }
        if list.runs.is_empty() {
            body.push(KeyedView::new(
                "empty",
                caption("No recorded service runs found"),
            ));
        }
        let peers = app.service_run_peers();
        let busy = reading_local
            || pending.is_some()
            || reading_peer
            || self.peer.as_ref().is_some_and(|peer| peer.catalog.queued());
        if !list.runs.is_empty() {
            body.push(KeyedView::new(
                "compare-runs",
                self.comparison_controls(peers, busy, reading_peer, ctx),
            ));
        }
        body.extend(list.runs.iter().map(|run| {
            let first = inspection::local_time(run.first);
            let last = inspection::local_time(run.last);
            let span = if first == last {
                first
            } else {
                format!("{first} → {last}")
            };
            let id = run.id.clone();
            let label = if self.current.as_ref() == Some(&id) {
                format!("{} · Last reported invocation", id.as_str())
            } else {
                id.as_str().to_owned()
            };
            let visit = visit.clone();
            KeyedView::new(
                run.id.as_str(),
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                    .automation_name(format!("Journal for invocation {}", run.id.as_str()))
                    .is_enabled(!busy)
                    .on_click(ctx.callback(move |_| {
                        message(Action::OpenServiceJournal(
                            visit.clone(),
                            ServiceJournal::Invocation(id.clone()),
                        ))
                    }))
                    .content(detail(&label, &span)),
            )
        }));
        body
    }

    fn comparison_controls(
        &self,
        peers: Vec<PeerChoice>,
        loading: bool,
        reading_peer: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let live_peer = self.peer.as_ref().and_then(|peer| {
            peers
                .iter()
                .find(|choice| choice.connection.pane == peer.choice.connection.pane)
                .cloned()
        });
        let peer_ready = self.peer.as_ref().is_none_or(|peer| {
            live_peer
                .as_ref()
                .is_some_and(|choice| choice.connection == peer.choice.connection)
        });
        let editing = self.editing_window();
        let locked = loading || editing;
        let peer_fields = self.peer_fields(peers, live_peer, locked, reading_peer, ctx);
        let [before, after] = Side::BOTH.map(|side| {
            let label = side.label();
            let (list, selection) = self.choices(side);
            let runs = list.map_or(&[][..], |list| list.runs.as_slice());
            let ids: Vec<_> = runs.iter().map(|run| run.id.clone()).collect();
            let selected = ids.iter().position(|id| selection == Some(id));
            let labels = runs
                .iter()
                .map(|run| format!("{} · {}", inspection::local_time(run.last), run.id.as_str()));
            let visit = self.visit.clone();
            let available = !locked && (side == Side::Before || peer_ready);
            let window = self.windows[side.index()].view(
                side,
                available && selected.is_some(),
                &self.visit,
                ctx,
            );
            StackPanel::new().spacing(3.0).children((
                caption(label),
                ComboBox::new()
                    .automation_name(format!("{label} service run"))
                    .items_source(labels)
                    .selected_index(selected)
                    .placeholder_text("Choose a service run")
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .is_enabled(available && !ids.is_empty())
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index
                            .and_then(|index| ids.get(index))
                            .map_or(Message::ControlIdle, |id| {
                                message(Action::EditServiceRunComparison(
                                    visit.clone(),
                                    Change::Run(side, id.clone()),
                                ))
                            })
                    })),
                window,
            ))
        });
        let visit = self.visit.clone();
        let severity_visit = self.visit.clone();
        StackPanel::new().spacing(4.0).children((
            before,
            peer_fields,
            after,
            Preset::menu(
                &self.visit,
                Preset::OPTIONS
                    .map(|preset| !locked && peer_ready && self.matched_ranges(preset).is_some()),
                ctx,
            ),
            journal_severity_combo(self.severity)
                .automation_name("Service run severity")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_enabled(!locked)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index
                        .and_then(|index| JournalSeverity::OPTIONS.get(index).copied())
                        .map_or(Message::ControlIdle, |severity| {
                            message(Action::EditServiceRunComparison(
                                severity_visit.clone(),
                                Change::Severity(severity),
                            ))
                        })
                })),
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(!loading && peer_ready && self.comparison().is_some())
                .on_click(ctx.callback(move |_| message(Action::CompareServiceRuns(visit.clone()))))
                .content("Compare run journals"),
        ))
    }

    fn peer_fields(
        &self,
        mut peers: Vec<PeerChoice>,
        live_peer: Option<PeerChoice>,
        busy: bool,
        reading: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if peers.is_empty() && self.peer.is_none() {
            return View::empty();
        }
        let selected = self.peer.as_ref().map_or(0, |peer| {
            if let Some(index) = peers
                .iter()
                .position(|other| other.connection.pane == peer.choice.connection.pane)
            {
                return index + 1;
            }
            let mut choice = peer.choice.clone();
            choice.label = format!("{} (disconnected)", choice.label);
            peers.push(choice);
            peers.len()
        });
        let labels = std::iter::once("This pane".to_owned())
            .chain(peers.iter().map(|peer| peer.label.clone()))
            .collect::<Vec<_>>();
        let choose_visit = self.visit.clone();
        let chooser = ComboBox::new()
            .automation_name("After SSH pane")
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .items_source(labels)
            .selected_index(Some(selected))
            .is_enabled(!busy)
            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                index.map_or(Message::ControlIdle, |index| {
                    let choice = index
                        .checked_sub(1)
                        .and_then(|index| peers.get(index))
                        .cloned();
                    message(Action::EditServiceRunComparison(
                        choose_visit.clone(),
                        Change::Peer(choice),
                    ))
                })
            }));
        let Some(peer) = &self.peer else {
            return chooser.into();
        };
        let edit_visit = self.visit.clone();
        let retry_visit = self.visit.clone();
        let find_visit = self.visit.clone();
        let find_peer = live_peer.clone();
        let current = live_peer
            .as_ref()
            .is_some_and(|live| live.connection == peer.choice.connection);
        let catalog = peer
            .catalog
            .view(&self.visit, peer.choice.connection, current, busy, ctx);
        let valid = ServiceUnit::parse_instance(peer.unit.trim()).is_ok();
        let status: View = if reading {
            caption("Reading After service runs…").into()
        } else if !current {
            caption("The After pane disconnected or reconnected. Load its service runs again.")
                .into()
        } else if !valid && !peer.unit.trim().is_empty() {
            caption("Enter an exact After systemd service instance.").into()
        } else {
            match peer.result.as_ref() {
                Some(Err(error)) => caption(&diagnostics::safe_text(error)).into(),
                Some(Ok(list)) if list.runs.is_empty() => {
                    caption("No recorded After service runs found").into()
                }
                Some(Ok(list)) if list.limited => {
                    caption("Earlier After service runs may be available in the journal").into()
                }
                Some(Ok(list)) if let Some(records) = list.scanned_records => caption(&format!(
                    "After times observed in the latest {records} journal records"
                ))
                .into(),
                _ => View::empty(),
            }
        };
        StackPanel::new().spacing(4.0).children((
            chooser,
            TextBox::new()
                .automation_name("After service unit")
                .placeholder_text("Systemd service unit")
                .text(&peer.unit)
                .is_enabled(!busy)
                .on_text_changed(ctx.callback(move |unit| {
                    message(Action::EditServiceRunComparison(
                        edit_visit.clone(),
                        Change::Unit(unit),
                    ))
                })),
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(!busy && valid && live_peer.is_some())
                .on_click(ctx.callback(move |_| {
                    live_peer.clone().map_or(Message::ControlIdle, |choice| {
                        message(Action::EditServiceRunComparison(
                            retry_visit.clone(),
                            Change::LoadPeer(choice),
                        ))
                    })
                }))
                .content("Load peer service runs"),
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(!busy && find_peer.is_some())
                .on_click(ctx.callback(move |_| {
                    find_peer.clone().map_or(Message::ControlIdle, |choice| {
                        message(Action::EditServiceRunComparison(
                            find_visit.clone(),
                            Change::FindPeerServices(choice),
                        ))
                    })
                }))
                .content("Find peer services"),
            catalog,
            status,
        ))
    }
}
