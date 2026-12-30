use super::*;
use w11term::events::{MatchWatch, OutputTrigger, OutputWatch};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
    pane: u64,
    watch: OutputWatch,
    matching: Option<MatchWatch>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    key: &'static str,
    pub label: &'static str,
    trigger: Option<OutputTrigger>,
}

pub(in crate::app) const CANCEL_MATCH_LABEL: &str = "Cancel matching line notification";
const CANCEL_MATCH: Choice = Choice {
    key: "cancel-match",
    label: CANCEL_MATCH_LABEL,
    trigger: None,
};

const CHOICES: [Choice; 7] = [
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
        key: "program-input",
        label: "Notify when a program needs input",
        trigger: Some(OutputTrigger::ProgramInput),
    },
    Choice {
        key: "program-finish",
        label: "Notify when a program finishes",
        trigger: Some(OutputTrigger::ProgramFinish),
    },
    Choice {
        key: "cancel-output",
        label: "Cancel output notification",
        trigger: None,
    },
];

pub(in crate::app) fn choice(label: &str) -> Option<Choice> {
    CHOICES
        .into_iter()
        .chain([CANCEL_MATCH])
        .find(|choice| choice.label == label)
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
            matching: live
                .session
                .events
                .match_watch()
                .filter(|watch| watch.armed()),
        })
    }

    pub(in crate::app) fn output_menu(&self) -> MenuItem {
        let Some(offer) = self.output_offer() else {
            return MenuItem::disabled("output-alerts", "Output notifications");
        };
        let selected = offer.watch.trigger();
        let mut label = match selected {
            None => "Output notifications".to_owned(),
            Some(OutputTrigger::NextOutput) => "Output notifications · Next output".to_owned(),
            Some(OutputTrigger::ProgramInput) => "Output notifications · Program input".to_owned(),
            Some(OutputTrigger::ProgramFinish) => {
                "Output notifications · Program finish".to_owned()
            }
            Some(OutputTrigger::QuietSeconds(seconds)) => {
                format!("Output notifications · {seconds}s quiet")
            }
        };
        let mut items = CHOICES
            .into_iter()
            .map(|item| command_menu_item(item.key, item.label, item.trigger != selected))
            .collect::<Vec<_>>();
        if let Some(watch) = offer.matching {
            label.push_str(" · Matching line");
            if let Some(interval) = watch.repeat() {
                label.push_str(&format!(" · {}s minimum", interval.seconds()));
            }
            items.push(command_menu_item(
                CANCEL_MATCH.key,
                CANCEL_MATCH.label,
                true,
            ));
        }
        MenuItem::submenu("output-alerts", label, items)
    }

    pub(super) fn watch_output(&self, offer: Offer, choice: Choice) {
        let Some(AppTab {
            page: Page::Terminal(live),
            ..
        }) = self.tabs.active()
        else {
            return;
        };
        if live.session.pane_id != offer.pane {
            return;
        }
        // Each operation is validated against its own generation and revision
        // by the session worker. The other watch may fire while the menu is open.
        let command = if choice == CANCEL_MATCH {
            let Some(watch) = offer.matching else { return };
            Command::WatchFind(watch, None)
        } else {
            Command::WatchOutput(offer.watch, choice.trigger)
        };
        let _ = live.session.input.send(command);
    }
}
