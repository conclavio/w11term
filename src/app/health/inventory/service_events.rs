use super::*;
use chrono::{DateTime, Utc};

const MENU: &str = "Logs around service events";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Event {
    Start,
    Exit,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Selection {
    unit: ServiceUnit,
    event: Event,
    window: LogEvent,
    host: Option<HostJournal>,
}

impl Selection {
    fn label(&self) -> String {
        let scope = self.host.map_or("Service journal", |host| host.label());
        let event = match self.event {
            Event::Start => "last start",
            Event::Exit => "last exit",
        };
        format!("{scope} around {event}")
    }

    pub(super) fn resolve(
        &self,
        details: &ServiceDetails,
    ) -> Option<(LogSource, String, LogEvent)> {
        // A refresh can change a timestamp or the canonical unit underneath
        // an open flyout. Never retarget an old click to another run.
        let valid = choices(&details.unit, details.started, details.finished);
        if !valid.contains(self) {
            return None;
        }
        let filter = JournalFilter::default();
        let (source, name) = match self.host {
            Some(host) => (LogSource::Host(host, filter), host.label().to_owned()),
            None => (
                LogSource::Target(InventoryTarget::Service(self.unit.clone()), filter),
                self.unit.name().to_owned(),
            ),
        };
        Some((source, name, self.window))
    }
}

fn choices(
    unit: &ServiceUnit,
    start: Option<DateTime<Utc>>,
    exit: Option<DateTime<Utc>>,
) -> Vec<Selection> {
    let mut choices = Vec::new();
    if !unit.has_journal() {
        return choices;
    }
    for (event, time) in [(Event::Start, start), (Event::Exit, exit)] {
        let Some(window) = time.and_then(LogEvent::new) else {
            continue;
        };
        for host in [None, Some(HostJournal::System), Some(HostJournal::Kernel)] {
            choices.push(Selection {
                unit: unit.clone(),
                event,
                window,
                host,
            });
        }
    }
    choices
}

pub(super) fn menu(
    details: &ServiceDetails,
    visit: &Arc<()>,
    enabled: bool,
    sender: LocalSender<Message>,
) -> View {
    let choices = choices(&details.unit, details.started, details.finished);
    if choices.is_empty() {
        return View::empty();
    }
    View::component::<EventMenu>(Input {
        choices,
        visit: visit.clone(),
        enabled,
        sender,
    })
}

#[derive(Clone)]
struct Input {
    visit: Arc<()>,
    choices: Vec<Selection>,
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && self.enabled == other.enabled
            && self.choices == other.choices
    }
}

struct EventMenu;

impl Component for EventMenu {
    type Input = Input;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Self::Input, _: &mut ViewContext<Self>) -> View {
        let visit = input.visit.clone();
        let choices = input.choices.clone();
        title_tools::button(MENU)
            .is_enabled(input.enabled)
            .content(
                FontIcon::new()
                    .glyph("\u{e823}")
                    .tooltip_with(title_tools::below(MENU)),
            )
            .menu(Menu::new(
                input
                    .choices
                    .iter()
                    .enumerate()
                    .map(|(index, choice)| MenuItem::item(index, choice.label())),
                input.sender.callback(move |label: String| {
                    choices
                        .iter()
                        .find(|choice| choice.label() == label)
                        .map_or(Message::ControlIdle, |choice| {
                            message(Action::OpenServiceJournal(
                                visit.clone(),
                                ServiceJournal::Event(choice.clone()),
                            ))
                        })
                }),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_offer_reported_times_and_keep_each_scope_distinct() {
        let unit = ServiceUnit::parse_instance("cache.service").unwrap();
        let start = DateTime::from_timestamp(1_767_225_900, 0).unwrap();
        let exit = DateTime::from_timestamp(1_782_864_450, 0).unwrap();
        assert!(choices(&unit, None, None).is_empty());
        let start_only = choices(&unit, Some(start), None);
        assert_eq!(start_only.len(), 3);
        assert!(start_only.iter().all(|c| c.label().ends_with("last start")));
        let both = choices(&unit, Some(start), Some(exit));
        assert_eq!(both.len(), 6);
        let kernel = both
            .iter()
            .find(|c| c.label() == "Kernel journal around last exit")
            .unwrap();
        assert_eq!(kernel.window.range, LogRange::around_sample(exit).unwrap());
        assert_eq!(kernel.window.at, exit);
        let later = exit + chrono::TimeDelta::milliseconds(100);
        assert!(!choices(&unit, Some(start), Some(later)).contains(kernel));
        assert!(!start_only.contains(kernel));
        assert!(!choices(&unit, Some(exit), Some(start)).contains(kernel));
        assert!(
            !choices(
                &ServiceUnit::parse_instance("other.service").unwrap(),
                None,
                Some(exit)
            )
            .contains(kernel)
        );
        assert!(choices(&unit, None, Some(exit)).contains(kernel));
    }
}
