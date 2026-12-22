//! A saved report cannot identify a live process. Keep the collection instant,
//! lookup ticket, reviewed target and viewer link local to this live report.
use super::*;
use w11term::ssh::health::{ProcessScope, Processes};

#[derive(Default)]
pub(in crate::app) struct State {
    pub(super) pending: Option<Arc<()>>,
    pub(super) notice: Option<String>,
    pub(in crate::app) draft: Option<syscall_view::ProcessDraft>,
    pub(in crate::app) viewer: Option<TabId>,
}

#[derive(Clone, Copy)]
pub enum Destination {
    Trace,
    Health,
}

/// Below this panel width, three icons beside a row leave no room for a name.
const INLINE_ACTIONS_WIDTH: f64 = 360.0;

pub(super) fn row(content: View, action: View, saved: bool, panel_width: f64) -> View {
    if !saved && panel_width < INLINE_ACTIONS_WIDTH {
        return StackPanel::new().spacing(4.0).children((content, action));
    }
    Grid::new()
        .columns([
            GridLength::STAR,
            GridLength::Pixel(if saved { 0.0 } else { 104.0 }),
        ])
        .column_spacing(4.0)
        .children((content, action))
}

impl TerminalApp {
    fn active_triage_processes(&self) -> Option<Connection> {
        let panel = &self.triage;
        let source = panel.profile_source?.connection;
        (panel.open
            && panel.resource == TriageResource::Cpu
            && panel.report_source().is_some()
            && matches!(panel.evidence_line(), None | Some(Focus::Finding { .. }))
            && self.profile_connection() == Some(source))
        .then_some(source)
    }

    pub(super) fn lookup_triage_process(
        &mut self,
        (source, started): (Connection, Instant),
        pid: NonZeroU32,
        command: String,
        expected_start: Option<u64>,
        destination: Destination,
        ctx: &ComponentContext<Self>,
    ) {
        if self.triage.trace.pending.is_some() || self.active_triage_processes() != Some(source) {
            return;
        }
        let Some(session) = self.triage_session() else {
            return;
        };
        let target = session.health_target(source.generation);
        let ticket = Arc::new(());
        self.triage.trace.pending = Some(ticket.clone());
        self.triage.trace.notice = Some(format!("Checking the name and start time of PID {pid}…"));
        let rejected = message(Action::LookupReady(
            ticket.clone(),
            pid,
            destination,
            Err("Process lookup unavailable.".into()),
        ));
        ctx.spawn_background_with_rejection(move |_| {
            let result = (|| -> anyhow::Result<u64> {
                let (_cancel, receiver) = tokio::sync::oneshot::channel();
                let snapshot = target?.sample_blocking(ProcessScope::Basic, receiver)?;
                let Processes::Sample(sample) = snapshot.processes else {
                    anyhow::bail!("Process list unavailable. Check the process in SSH Health.");
                };
                // Include network time at both ends. A process that started
                // during collection must be selected from the live list.
                let Some(process) = sample.matching_process_before(pid.get(), &command, started.elapsed()) else {
                    anyhow::bail!("Could not verify PID {pid} from this report. Select a current process in SSH Health.");
                };
                anyhow::ensure!(expected_start.is_none_or(|ticks| ticks == process.start_ticks()),
                    "PID {pid} belongs to a different process. Select a current process in SSH Health.");
                Ok(process.start_ticks())
            })().map_err(|error| display_output(&format!("{error:#}")));
            message(Action::LookupReady(ticket, pid, destination, result))
        }, rejected);
    }

    pub(super) fn finish_triage_process_lookup(
        &mut self,
        ticket: Arc<()>,
        pid: NonZeroU32,
        destination: Destination,
        result: Result<u64, String>,
        ctx: &ComponentContext<Self>,
    ) {
        if self
            .triage
            .trace
            .pending
            .take_if(|current| Arc::ptr_eq(current, &ticket))
            .is_none()
        {
            return;
        }
        self.triage.trace.notice = None;
        let Some(source) = self.active_triage_processes() else {
            return;
        };
        match result {
            Ok(started) if matches!(destination, Destination::Health) => {
                if let Some(process) = self.triage.busy_processes.iter().find(|p| p.pid == pid) {
                    self.inspect_triage_process(source, pid, started, process.command.clone(), ctx);
                }
            }
            Ok(started) => {
                self.triage.search = None;
                self.triage.trace.draft =
                    Some(syscall_view::ProcessDraft::new(source, pid, started))
            }
            Err(error) => self.triage.trace.notice = Some(error),
        }
    }

    pub(in crate::app) fn reconcile_triage_trace(&mut self) {
        let state = &self.triage.trace;
        if (state.pending.is_some() || state.draft.is_some() || state.notice.is_some())
            && self.active_triage_processes().is_none()
        {
            self.triage.trace = State::default();
        }
    }

    pub(in crate::app) fn triage_trace_return(&self) -> Option<(TabId, Connection)> {
        let viewer = self.triage.trace.viewer?;
        let source = self.triage.profile_source?.connection;
        self.triage.report_source()?;
        self.live_trace_return(viewer, source.pane, source.generation)
            .then_some((viewer, source))
    }

    pub(in crate::app) fn triage_trace_back(&self, viewer: TabId) -> Option<Message> {
        let (owner, _) = self.triage_trace_return()?;
        (owner == viewer && self.tabs.active_id() == Some(viewer))
            .then(|| message(Action::ReturnFromTrace(viewer)))
    }

    pub(super) fn resume_triage_from_trace(&mut self, viewer: TabId, ctx: &ComponentContext<Self>) {
        if self.triage_trace_back(viewer).is_none() {
            return;
        }
        let Some(LiveReport {
            connection: source, ..
        }) = self.triage.profile_source
        else {
            return;
        };
        let Some(tab) = self.tab_for_pane(source.pane) else {
            return;
        };
        if self.tabs.select(tab) {
            self.sync_selection(ctx);
            self.activate(ctx);
            self.triage.trace.viewer = None;
            self.set_diagnostics_drawer(Some(diagnostics::Drawer::Triage));
        }
    }
}
