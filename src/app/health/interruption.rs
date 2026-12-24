//! Look up a pane's last disconnect or recovery in the current host's logs.
use super::*;
use chrono::{DateTime, Local, Utc};
use w11term::{
    events::SshConnectionPhase,
    ssh::health::{HostJournal, LogRange},
};

const MENU: &str = "Logs around SSH interruption";

#[derive(Clone, Copy, PartialEq, Eq)]
struct Incident {
    source: Connection,
    lost: DateTime<Utc>,
    restored: DateTime<Utc>,
    elapsed_ms: u64,
}

#[derive(Clone, Copy)]
pub struct Request {
    incident: Incident,
    at: DateTime<Utc>,
    journal: HostJournal,
}

impl Incident {
    fn choices(self) -> impl Iterator<Item = (String, Request)> {
        [("disconnect", self.lost), ("recovery", self.restored)]
            .into_iter()
            .flat_map(move |(event, at)| {
                HostJournal::OPTIONS.into_iter().map(move |journal| {
                    let name = format!("{} at {event}", journal.label());
                    (
                        name,
                        Request {
                            incident: self,
                            at,
                            journal,
                        },
                    )
                })
            })
    }
}

impl TerminalApp {
    fn health_incident(&self) -> Option<Incident> {
        let source = self.health.connection?;
        if self.health.section() != Some(Section::Overview) || self.health.trace_draft.is_some() {
            return None;
        }
        let session = self.triage_session()?;
        if session.pane_id != source.pane
            || session.health_connection_generation() != Some(source.generation)
        {
            return None;
        }
        let (connection, gap) = session.events.connection_with_interruption();
        if connection.phase != Some(SshConnectionPhase::Connected) {
            return None;
        }
        let gap = gap?;
        let time = |ms| DateTime::from_timestamp_millis(i64::try_from(ms).ok()?);
        Some(Incident {
            source,
            lost: time(gap.started_unix_ms)?,
            restored: time(gap.restored_unix_ms()?)?,
            elapsed_ms: gap.elapsed_ms(),
        })
    }

    pub(super) fn interruption_journals(&self, ctx: &ViewContext<Self>) -> Option<KeyedView> {
        let incident = self.health_incident()?;
        Some(KeyedView::new(
            "ssh-interruption",
            View::component::<JournalMenu>(Input {
                incident,
                sender: ctx.sender(),
            }),
        ))
    }

    pub(super) fn open_interruption_journal(&mut self, request: Request) {
        // A menu can outlive its connection. Shared Health history alone
        // cannot identify the pane or the particular disconnect we reviewed.
        if self.health_incident() != Some(request.incident) {
            return;
        }
        let Some(range) = LogRange::around_sample(request.at) else {
            return;
        };
        // A reboot may explain a loss. Leave the boot filter unset so the
        // journal can show both sides, including earlier kernel messages.
        let browser = LogDestination::Host(request.journal)
            .browser(range, "Back to SSH Health", None)
            .with_event(Some(request.at));
        self.open_health_inventory(browser);
    }
}

#[derive(Clone)]
struct Input {
    incident: Incident,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        self.incident == other.incident
    }
}

struct JournalMenu;

impl Component for JournalMenu {
    type Input = Input;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Self::Input, _: &mut ViewContext<Self>) -> View {
        let incident = input.incident;
        let lost = incident.lost.with_timezone(&Local);
        let restored = incident.restored.with_timezone(&Local);
        let elapsed = command_history::elapsed_label(incident.elapsed_ms);
        let label = format!("Last disconnect {} · {elapsed}", lost.format("%H:%M:%S"));
        let help = format!(
            "Disconnected {}\nRecovered {}\nOpen five minutes of journal entries around either time. Times observed on Windows.",
            lost.format("%Y-%m-%d %H:%M:%S %:z"),
            restored.format("%Y-%m-%d %H:%M:%S %:z"),
        );
        Button::new()
            .automation_name(MENU)
            .automation_help_text(&help)
            .style(ButtonStyle::Subtle)
            .padding(Thickness::new(3., 0., 3., 0.))
            .horizontal_alignment(HorizontalAlignment::Left)
            .content(
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.)
                    .children((
                        FontIcon::new().glyph("\u{e823}"),
                        caption(&label).vertical_alignment(VerticalAlignment::Center),
                        FontIcon::new().glyph("\u{e70d}"),
                    ))
                    .tooltip_with(title_tools::below(help)),
            )
            .menu(Menu::new(
                incident
                    .choices()
                    .enumerate()
                    .map(|(index, (label, _))| MenuItem::item(index, label)),
                input.sender.callback(move |label: String| {
                    incident
                        .choices()
                        .find(|(name, _)| name == &label)
                        .map_or(Message::ControlIdle, |(_, request)| {
                            Message::Health(Action::InterruptionJournal(request))
                        })
                }),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_choices_pin_both_clock_readings_to_the_original_connection() {
        let incident = Incident {
            source: Connection {
                pane: 4,
                generation: 7,
            },
            lost: "2026-11-01T01:59:59.900-07:00".parse().unwrap(),
            restored: "2026-11-01T01:00:01.200-08:00".parse().unwrap(),
            elapsed_ms: 1300,
        };
        let choices: Vec<_> = incident.choices().collect();
        assert_eq!(choices.len(), 4);
        for (name, request) in choices {
            let time = if name.ends_with("disconnect") {
                incident.lost
            } else {
                incident.restored
            };
            assert_eq!(request.at, time);
            assert_eq!(
                name.starts_with("Kernel"),
                request.journal == HostJournal::Kernel
            );
            let (from, before) = LogRange::around_sample(request.at).unwrap().bounds();
            assert_eq!(from.timestamp(), time.timestamp() - 150);
            assert_eq!(before.timestamp(), time.timestamp() + 150);
            assert!(request.incident == incident);
            let changed = Incident {
                source: Connection {
                    pane: 4,
                    generation: 8,
                },
                ..incident
            };
            assert!(request.incident != changed);
        }
    }
}
