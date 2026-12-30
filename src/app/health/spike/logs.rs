//! Freeze the menu and all four log destinations to one observed sample.
use super::*;
use std::sync::Weak;
use w11term::ssh::health::{JournalBootId, LogRange};

#[derive(Clone)]
pub struct Request {
    source: Connection,
    sample: Weak<Snapshot>,
    destination: LogDestination,
}

impl TerminalApp {
    pub(in crate::app::health) fn open_spike_logs(&mut self, request: Request) {
        let Some(reading) = &self.health.reading else {
            return;
        };
        if self.health.section() != Some(Section::Overview)
            || self.health.connection != Some(request.source)
            || !self.health.sampling.paused()
            || !matches!(self.health.spike, Watch::Held(_))
            || !request.sample.ptr_eq(&Arc::downgrade(&reading.snapshot))
            || self.triage_session().is_none_or(|session| {
                session.pane_id != request.source.pane
                    || session.health_connection_generation() != Some(request.source.generation)
            })
        {
            return;
        }
        // Center the request on the Windows observation, even if the user
        // returned to the frozen reading much later from another pane.
        let Some(range) = LogRange::around_sample(reading.timestamp) else {
            return;
        };
        let boot = reading
            .snapshot
            .boot_id
            .as_deref()
            .and_then(JournalBootId::from_kernel_id);
        let browser = request
            .destination
            .interval_browser(range, "Back to SSH Health", boot)
            .with_event(Some(reading.timestamp.to_utc()));
        self.open_health_inventory(browser);
    }
}

#[derive(Clone)]
pub(super) struct Input {
    pub(super) source: Connection,
    pub(super) sample: Weak<Snapshot>,
    pub(super) hit: Hit,
    pub(super) sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source && self.hit == other.hit && self.sample.ptr_eq(&other.sample)
    }
}

// Avoid rebuilding the flyout on every timer tick.
pub(super) struct Logs;

impl Component for Logs {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let Input {
            source,
            sample,
            hit,
            sender,
        } = input.clone();
        let tip = "Open five minutes of logs around the spike · Time observed on Windows";
        Button::new()
            .automation_name("Logs around health spike")
            .automation_help_text(tip)
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Left)
            .padding(Thickness::new(3., 0., 3., 0.))
            .content(
                Grid::new()
                    .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                    .column_spacing(6.)
                    .children((
                        FontIcon::new().glyph("\u{e823}"),
                        caption(&format!("Paused · {}", hit.description()))
                            .grid_column(1)
                            .vertical_alignment(VerticalAlignment::Center),
                        FontIcon::new().grid_column(2).glyph("\u{e70d}"),
                    ))
                    .tooltip_with(title_tools::below(tip)),
            )
            .menu(LogDestination::menu(sender, move |destination| {
                Message::Health(Action::SpikeLogs(Request {
                    source,
                    sample: sample.clone(),
                    destination,
                }))
            }))
    }
}
