//! Read logs around a selected triage observation using an already verified SSH pane.
use super::*;
use chrono::{DateTime, Local, Utc};
use w11term::ssh::{
    TriageSample,
    health::{HostJournal, LogRange},
};
use w11term::triage_comparison::{
    ColumnComparison, JournalPair, compact_local_window, journal_window,
};

#[derive(Clone, PartialEq, Eq)]
enum Position {
    Line(Focus),
    Columns(usize, Option<usize>),
    Pinned(Box<TablePosition>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Window {
    Single(LogRange, Option<DateTime<Utc>>),
    Pair(JournalPair),
}

#[derive(Clone)]
pub(in crate::app) struct Reading {
    visit: Weak<[usize]>,
    position: Position,
    pub(in crate::app) source: Connection,
    pub(in crate::app) transport: u64,
    epoch: u64,
}

impl PartialEq for Reading {
    fn eq(&self, other: &Self) -> bool {
        self.visit.ptr_eq(&other.visit)
            && self.position == other.position
            && self.source == other.source
            && self.transport == other.transport
            && self.epoch == other.epoch
    }
}

impl Reading {
    pub(in crate::app) fn matches(&self, panel: &Panel) -> bool {
        panel.journal_selection().is_some_and(|(_, _, selection)| {
            selection.visit().ptr_eq(&self.visit)
                && self.position == Position::Line(selection.focus)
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
    window: Window,
    scope: HostJournal,
}

// Keep the native flyout and its callback alive through unrelated terminal
// repaints. Replacing the button while its menu is open loses the selection.
#[derive(Clone)]
struct MenuInput {
    reading: Reading,
    window: Window,
    help: String,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.reading == other.reading && self.window == other.window && self.help == other.help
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
        let window = input.window;
        let (name, when) = match window {
            Window::Single(_, Some(_)) => ("Logs for triage reading", "at reading"),
            Window::Single(_, None) => ("Logs for triage reading", "during check"),
            Window::Pair(pair) => (
                "Compare triage journals",
                if pair.timed {
                    "around readings"
                } else {
                    "during checks"
                },
            ),
        };
        let label = move |scope: HostJournal| match window {
            Window::Single(..) => format!("{} {when}", scope.label()),
            Window::Pair(_) => format!("Compare {}s {when}", scope.label().to_ascii_lowercase()),
        };
        title_tools::button(name)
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
                                window,
                                scope,
                            }))
                        })
                }),
            ))
    }
}

impl TerminalApp {
    fn journal_reading(&self, paired: bool) -> Option<(Reading, String)> {
        let panel = &self.triage;
        if !panel.open || panel.pending.is_some() || panel.trace.draft.is_some() {
            return None;
        }
        let (report, visit, position) = if !paired {
            let (report, _, selection) = panel.journal_selection()?;
            (report, selection.visit(), Position::Line(selection.focus))
        } else if let Some(comparison) = &panel.comparison {
            let (page, index, interval) = comparison.journal_position()?;
            if !comparison.model.same_endpoint() {
                return None;
            }
            (
                comparison.model.reports()[0].as_ref(),
                page,
                Position::Columns(index, interval),
            )
        } else {
            let (report, _, selection) = panel.journal_selection()?;
            let pin = TablePosition::Pair(panel.active_pair()?);
            (report, selection.visit(), Position::Pinned(Box::new(pin)))
        };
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
                visit,
                position,
                source,
                transport,
                epoch: self.selection_epoch,
            },
            diagnostics::ssh_endpoint(user, host, port),
        ))
    }

    pub(super) fn triage_journals(&self, row: Option<&str>, ctx: &ViewContext<Self>) -> View {
        let Some((reading, endpoint)) = self.journal_reading(false) else {
            return View::empty();
        };
        let Some((_, sample, _)) = self.triage.journal_selection() else {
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
            window: Window::Single(range, event),
            help,
            sender: ctx.sender(),
        })
    }

    pub(super) fn triage_journal_pair(
        &self,
        table: &ColumnComparison<'_>,
        ctx: &ViewContext<Self>,
    ) -> Option<View> {
        let pair = table.journals?;
        let (reading, endpoint) = self.journal_reading(true)?;
        let [before, after] = pair.ranges.map(|range| {
            let (start, end) = range.bounds();
            let stamp = |t: DateTime<Utc>| {
                t.with_timezone(&Local)
                    .format("%Y-%m-%d %H:%M:%S %:z")
                    .to_string()
            };
            format!("{} to {} (exclusive)", stamp(start), stamp(end))
        });
        let [first, second] = table.labels();
        let kind = if pair.timed {
            "around the two readings"
        } else {
            "during the two checks"
        };
        let help = format!(
            "Compare journals {kind} on {endpoint}\n{first} · {before}\n{second} · {after}"
        );
        Some(View::component::<JournalMenu>(MenuInput {
            reading,
            window: Window::Pair(pair),
            help,
            sender: ctx.sender(),
        }))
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
                .journal_reading(matches!(request.window, Window::Pair(_)))
                .is_some_and(|(current, _)| current == request.reading)
        {
            return;
        }
        match request.window {
            Window::Single(range, event) => {
                self.show_triage_journal(request.reading, request.scope, range, event, ctx)
            }
            Window::Pair(pair) => {
                self.compare_triage_journals(request.reading.source, pair, request.scope, ctx)
            }
        }
    }
}
