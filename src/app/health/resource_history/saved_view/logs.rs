use super::*;
use crate::app::health::{LogDestination, oom::Evidence};
use w11term::ssh::health::{HostJournal, JournalBootId};

const MENU: &str = "Logs around sample…";

pub struct Request {
    visit: Arc<()>,
    source: Connection,
    interval: usize,
    destination: Destination,
}

enum Destination {
    AroundSample(LogDestination),
    OomIncrease,
}

pub(super) fn oom_button(
    source: Connection,
    interval: usize,
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let visit = visit.clone();
    Button::new()
        .horizontal_alignment(HorizontalAlignment::Left)
        .style(ButtonStyle::Subtle)
        .on_click(ctx.callback(move |_| {
            Message::Health(Action::SavedIntervalLogs(Request {
                visit: visit.clone(),
                source,
                interval,
                destination: Destination::OomIncrease,
            }))
        }))
        .content("Kernel journal for this OOM increase")
}

pub(super) fn button(
    source: Connection,
    interval: usize,
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<LogMenu>(MenuInput {
        source,
        interval,
        visit: visit.clone(),
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct MenuInput {
    source: Connection,
    interval: usize,
    visit: Arc<()>,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
            && self.interval == other.interval
            && Arc::ptr_eq(&self.visit, &other.visit)
    }
}

struct LogMenu;

impl Component for LogMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(_: &MenuInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let MenuInput {
            source,
            interval,
            visit,
            sender,
        } = input.clone();
        Button::new()
            .automation_name(MENU)
            .horizontal_alignment(HorizontalAlignment::Left)
            .style(ButtonStyle::Subtle)
            .content(MENU)
            .menu(LogDestination::menu(sender, move |destination| {
                Message::Health(Action::SavedIntervalLogs(Request {
                    visit: visit.clone(),
                    source,
                    interval,
                    destination: Destination::AroundSample(destination),
                }))
            }))
    }
}

impl TerminalApp {
    pub(in crate::app::health) fn open_health_interval_logs(&mut self, request: Request) {
        let Some(saved::ViewState::History(State::Ready {
            visit,
            loaded,
            inspection,
            baseline_picker: None,
            ..
        })) = &self.health.saved
        else {
            return;
        };
        if !self.health.open
            || self.export.pending.is_some()
            || !Arc::ptr_eq(visit, &request.visit)
            || inspection.selected != request.interval
            || self
                .triage_session()
                .and_then(|live| saved_logs::connection(live, loaded.doc.endpoint.parts()))
                != Some(request.source)
        {
            return;
        }
        let Some(slot) = loaded
            .doc
            .window
            .intervals()
            .nth(request.interval)
            .and_then(|(_, slot)| slot)
        else {
            return;
        };
        let boot = loaded
            .doc
            .window
            .boot_id
            .as_deref()
            .and_then(JournalBootId::from_kernel_id);
        let (destination, range) = match request.destination {
            Destination::AroundSample(destination) => (
                destination,
                slot.last_sampled_at.and_then(saved_logs::range_around),
            ),
            Destination::OomIncrease if boot.is_some() => (
                LogDestination::Host(HostJournal::Kernel),
                slot.oom_increase.and_then(OomIncrease::range),
            ),
            Destination::OomIncrease => return,
        };
        let Some(range) = range else { return };
        let evidence = match request.destination {
            Destination::OomIncrease => {
                loaded
                    .evidence_history()
                    .zip(boot.clone())
                    .map(|(history, boot)| Evidence {
                        history,
                        age: (SLOTS - 1 - request.interval) as u64 * POLL.as_secs(),
                        boot,
                        range,
                    })
            }
            Destination::AroundSample(_) => None,
        };
        self.open_saved_health_logs(
            request.source,
            loaded.doc.endpoint.label(),
            destination
                .interval_browser(range, "Back to interval", boot)
                .with_oom_evidence(evidence),
        );
    }
}
