use super::*;
use w11term::ssh::health::{HostJournal, LogRange};

const MENU: &str = "Journal around storage peak…";

#[derive(Clone, Copy, PartialEq, Eq)]
struct Choice {
    side: usize,
    direction: StorageDirection,
    source: Connection,
    label: &'static str,
    scope: HostJournal,
}

impl Choice {
    fn menu_label(self) -> String {
        format!("{} · {}", self.label, self.scope.label())
    }
}

pub struct Request {
    visit: Arc<()>,
    choice: Choice,
}

fn reports(state: &State) -> Option<(&Arc<()>, [Option<&Report>; 2])> {
    match state {
        State::Ready(visit, loaded) => Some((
            &visit.token,
            [
                Some(&loaded.before.report),
                loaded.after.as_ref().map(|after| after.report.as_ref()),
            ],
        )),
        State::Recording(recording) if recording.picker.is_none() => {
            Some((&recording.log_visit, [Some(&recording.report), None]))
        }
        State::Compared {
            visit,
            baseline,
            recording,
        } => Some((
            &visit.token,
            [Some(&baseline.report), Some(&recording.report)],
        )),
        _ => None,
    }
}

fn peak_range(report: &Report, direction: StorageDirection) -> Option<LogRange> {
    let sample = report.coverage(direction).peak?.sample;
    saved_logs::range_around(sample.sample_time().ok()?)
}

pub(super) fn button(
    state: &State,
    session: &Session,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> Option<View> {
    let (visit, reports) = reports(state)?;
    let names = if reports[1].is_some() {
        [
            ["Before read peak", "Before write peak"],
            ["After read peak", "After write peak"],
        ]
    } else {
        [
            ["Read peak", "Write peak"],
            ["After read peak", "After write peak"],
        ]
    };
    let mut choices = Vec::new();
    for (side, report) in reports.into_iter().enumerate() {
        let Some(report) = report else { continue };
        let Some(source) = saved_logs::connection(session, report.endpoint()) else {
            continue;
        };
        for (direction, label) in [StorageDirection::Read, StorageDirection::Write]
            .into_iter()
            .zip(names[side])
        {
            if peak_range(report, direction).is_some() {
                choices.extend(HostJournal::OPTIONS.map(|scope| Choice {
                    side,
                    direction,
                    source,
                    label,
                    scope,
                }));
            }
        }
    }
    (!choices.is_empty()).then(|| {
        View::component::<PeakMenu>(Input {
            visit: visit.clone(),
            choices,
            enabled,
            sender: ctx.sender(),
        })
    })
}

#[derive(Clone)]
struct Input {
    visit: Arc<()>,
    choices: Vec<Choice>,
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && self.choices == other.choices
            && self.enabled == other.enabled
    }
}

struct PeakMenu;

impl Component for PeakMenu {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let items = input.choices.iter().map(|choice| {
            let label = choice.menu_label();
            MenuItem::item(label.clone(), label)
        });
        let visit = input.visit.clone();
        let choices = input.choices.clone();
        let select = input.sender.callback(move |label: String| {
            let Some(choice) = choices.iter().find(|choice| choice.menu_label() == label) else {
                return Message::ControlIdle;
            };
            history_message(HistoryAction::PeakLogs(Request {
                visit: visit.clone(),
                choice: *choice,
            }))
        });
        Button::new()
            .automation_name(MENU)
            .horizontal_alignment(HorizontalAlignment::Left)
            .style(ButtonStyle::Subtle)
            .is_enabled(input.enabled)
            .content(MENU)
            .menu(Menu::new(items, select))
    }
}

impl TerminalApp {
    pub(super) fn open_process_storage_peak_logs(&mut self, request: Request) {
        let (Some(saved::ViewState::ProcessStorageHistory(state)), Some(session)) =
            (&self.health.saved, self.triage_session())
        else {
            return;
        };
        let Some((visit, reports)) = reports(state) else {
            return;
        };
        let choice = request.choice;
        let Some(report) = reports[choice.side] else {
            return;
        };
        if !self.health.open
            || self.export.pending.is_some()
            || !Arc::ptr_eq(visit, &request.visit)
            || saved_logs::connection(session, report.endpoint()) != Some(choice.source)
        {
            return;
        }
        let Some(range) = peak_range(report, choice.direction) else {
            return;
        };
        let (host, user, port) = report.endpoint();
        let endpoint = diagnostics::ssh_endpoint(
            &diagnostics::safe_text(user),
            &diagnostics::safe_text(host),
            port,
        );
        self.open_saved_health_logs(
            choice.source,
            endpoint,
            LogDestination::Host(choice.scope).browser(range, "Back to storage history", None),
        );
    }
}
