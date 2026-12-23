//! Read logs around a selected triage observation using an already verified SSH pane.
use super::*;
use chrono::{DateTime, Local, Utc};
use w11term::ssh::{
    TriageSample,
    health::{HostJournal, LogRange},
};
use w11term::triage_comparison::{compact_local_window, journal_window};

#[derive(Clone)]
pub(in crate::app) struct Reading {
    visit: Weak<[usize]>,
    focus: Focus,
    pub(in crate::app) source: Connection,
    pub(in crate::app) transport: u64,
    epoch: u64,
}

impl PartialEq for Reading {
    fn eq(&self, other: &Self) -> bool {
        self.visit.ptr_eq(&other.visit)
            && self.focus == other.focus
            && self.source == other.source
            && self.transport == other.transport
            && self.epoch == other.epoch
    }
}

impl Reading {
    pub(in crate::app) fn matches(&self, panel: &Panel) -> bool {
        panel.journal_selection().is_some_and(|(_, _, selection)| {
            selection.visit().ptr_eq(&self.visit) && selection.focus == self.focus
        })
    }
}

impl Panel {
    fn journal_selection(&self) -> Option<(&TriageReport, &TriageSample, &source::Selection)> {
        if self.pending.is_some() || self.trace.draft.is_some() || self.repeat.is_some() {
            return None;
        }
        let (report, probe, selection) = if let Some(view) = &self.comparison {
            let inspection = view.inspection.as_ref()?;
            (
                &view.model.reports()[inspection.side],
                inspection.probe,
                &inspection.selection,
            )
        } else {
            (self.report_source()?, self.sample, self.source.as_ref()?)
        };
        Some((report, report.collection.samples.get(probe)?, selection))
    }
}

#[derive(Clone)]
pub struct Request {
    reading: Reading,
    range: LogRange,
    event: Option<DateTime<Utc>>,
    scope: HostJournal,
}

// Keep the native flyout and its callback alive through unrelated terminal
// repaints. Replacing the button while its menu is open loses the selection.
#[derive(Clone)]
struct MenuInput {
    reading: Reading,
    range: LogRange,
    event: Option<DateTime<Utc>>,
    help: String,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.reading == other.reading
            && self.range == other.range
            && self.event == other.event
            && self.help == other.help
    }
}

struct JournalMenu;

impl Component for JournalMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(_: &MenuInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let reading = input.reading.clone();
        let range = input.range;
        let event = input.event;
        let when = if event.is_some() {
            "at reading"
        } else {
            "during check"
        };
        let label = move |scope: HostJournal| format!("{} {when}", scope.label());
        title_tools::button("Logs for triage reading")
            .automation_help_text(&input.help)
            .content(
                FontIcon::new()
                    .glyph("\u{e823}")
                    .tooltip_with(title_tools::below(input.help.clone())),
            )
            .menu(Menu::new(
                HostJournal::OPTIONS
                    .into_iter()
                    .enumerate()
                    .map(|(i, scope)| MenuItem::item(i, label(scope))),
                input.sender.callback(move |name: String| {
                    HostJournal::OPTIONS
                        .into_iter()
                        .find(|&scope| label(scope) == name)
                        .map_or(Message::ControlIdle, |scope| {
                            message(Action::OpenJournal(Request {
                                reading: reading.clone(),
                                range,
                                event,
                                scope,
                            }))
                        })
                }),
            ))
    }
}

impl TerminalApp {
    fn journal_reading(&self) -> Option<(Reading, &TriageSample, String)> {
        if !self.triage.open {
            return None;
        }
        let (report, sample, selection) = self.triage.journal_selection()?;
        let session = self.triage_session()?;
        let source = Connection {
            pane: session.pane_id,
            generation: session.health_connection_generation()?,
        };
        let link = session.ssh_connection_at(source.generation)?;
        let transport = link.transport_id();
        let (host, user, port, key) = link.verified_endpoint();
        if key.is_empty()
            || !report.target.matches_endpoint(host, user, port, key)
            || (self.triage.comparison.is_none()
                && self
                    .triage
                    .profile_source
                    .is_some_and(|origin| !origin.matches(source, transport)))
        {
            return None;
        }
        Some((
            Reading {
                visit: selection.visit(),
                focus: selection.focus,
                source,
                transport,
                epoch: self.selection_epoch,
            },
            sample,
            diagnostics::ssh_endpoint(user, host, port),
        ))
    }

    pub(super) fn triage_journals(&self, row: Option<&str>, ctx: &ViewContext<Self>) -> View {
        let Some((reading, sample, endpoint)) = self.journal_reading() else {
            return View::empty();
        };
        let Some((range, event)) = journal_window(sample, row) else {
            return View::empty();
        };
        let help = if let Some(at) = event {
            format!(
                "Five minutes around {} on {endpoint}",
                at.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S %:z")
            )
        } else {
            let window = compact_local_window(sample.started_unix_ms, sample.finished_unix_ms)
                .unwrap_or_default();
            format!(
                "No exact reading time. Show logs during the {} check on {endpoint}\n{window}",
                sample.id
            )
        };
        View::component::<JournalMenu>(MenuInput {
            reading,
            range,
            event,
            help,
            sender: ctx.sender(),
        })
    }

    pub(super) fn evidence_heading(
        &self,
        key: String,
        label: String,
        row: Option<&str>,
        ctx: &ViewContext<Self>,
    ) -> KeyedView {
        KeyedView::new(
            key,
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBlock::new()
                        .text(label)
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    Border::new()
                        .grid_column(1)
                        .content(self.triage_journals(row, ctx)),
                )),
        )
    }

    pub(super) fn open_triage_journal(&mut self, request: Request, ctx: &ComponentContext<Self>) {
        // A queued click must still belong to this line, report visit and SSH connection.
        if self.picker.is_some()
            || self.switcher.is_some()
            || !self.can_open_window_dialog()
            || !self
                .journal_reading()
                .is_some_and(|(current, _, _)| current == request.reading)
        {
            return;
        }
        self.show_triage_journal(
            request.reading,
            request.scope,
            request.range,
            request.event,
            ctx,
        );
    }
}
