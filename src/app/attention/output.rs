use super::*;
use w11term::events::{OutputTrigger, OutputWatch};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    pane: u64,
    watch: OutputWatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    key: &'static str,
    pub label: &'static str,
    trigger: Option<OutputTrigger>,
}

const CHOICES: [Choice; 5] = [
    Choice {
        key: "next-output",
        label: "Notify on next terminal output",
        trigger: Some(OutputTrigger::NextOutput),
    },
    Choice {
        key: "quiet-10",
        label: "Notify after 10 seconds without output",
        trigger: Some(OutputTrigger::QuietSeconds(10)),
    },
    Choice {
        key: "quiet-60",
        label: "Notify after 1 minute without output",
        trigger: Some(OutputTrigger::QuietSeconds(60)),
    },
    Choice {
        key: "quiet-300",
        label: "Notify after 5 minutes without output",
        trigger: Some(OutputTrigger::QuietSeconds(300)),
    },
    Choice {
        key: "cancel-output",
        label: "Cancel output notification",
        trigger: None,
    },
];

pub(in crate::app) fn choice(label: &str) -> Option<Choice> {
    CHOICES.into_iter().find(|choice| choice.label == label)
}

pub(in crate::app) fn message(offer: Option<Offer>, choice: Choice) -> Message {
    offer.map_or(Message::ControlIdle, |offer| {
        Message::Attention(Action::WatchOutput(offer, choice))
    })
}

impl TerminalApp {
    pub(in crate::app) fn output_offer(&self) -> Option<Offer> {
        let Page::Terminal(live) = &self.tabs.active()?.page else {
            return None;
        };
        Some(Offer {
            pane: live.session.pane_id,
            watch: live.session.events.output_watch()?,
        })
    }

    pub(in crate::app) fn output_menu(&self) -> MenuItem {
        let Some(offer) = self.output_offer() else {
            return MenuItem::disabled("output-alerts", "Output notifications");
        };
        let selected = offer.watch.trigger();
        let label = match selected {
            None => "Output notifications".to_owned(),
            Some(OutputTrigger::NextOutput) => "Output notifications · Next output".to_owned(),
            Some(OutputTrigger::QuietSeconds(seconds)) => {
                format!("Output notifications · {seconds}s quiet")
            }
        };
        MenuItem::submenu(
            "output-alerts",
            label,
            CHOICES
                .into_iter()
                .map(|item| command_menu_item(item.key, item.label, item.trigger != selected))
                .collect::<Vec<_>>(),
        )
    }

    pub(super) fn watch_output(&self, offer: Offer, choice: Choice) {
        if self.output_offer() == Some(offer)
            && let Some(AppTab {
                page: Page::Terminal(live),
                ..
            }) = self.tabs.active()
        {
            let _ = live
                .session
                .input
                .send(Command::WatchOutput(offer.watch, choice.trigger));
        }
    }
}
