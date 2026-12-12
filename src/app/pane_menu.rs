//! Session actions shared by tab headers and disclosed sidebar panes.
use super::*;

// Capture the exit that was offered, even if the same pane has exited again
// by the time WinUI delivers the click. Titles do not affect this identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Offer {
    pub(super) pane: u64,
    restart: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    CopyAddress,
    Restart(u64),
}

impl Offer {
    pub(super) fn capture(live: &LiveTab) -> Self {
        Self {
            pane: live.session.pane_id,
            restart: live.session.events.restart_token(),
        }
    }

    pub(super) fn append(self, live: &LiveTab, items: &mut Vec<MenuItem>) {
        if live.quick_connect_address().is_some() {
            items.push(MenuItem::item("copy-address", live_profile::COPY_ADDRESS));
        }
        if self.restart.is_some() {
            items.push(MenuItem::item("restart-exited", RESTART_EXITED_PANE));
        }
    }

    pub(super) fn action(self, label: &str) -> Option<Action> {
        match label {
            live_profile::COPY_ADDRESS => Some(Action::CopyAddress),
            RESTART_EXITED_PANE => self.restart.map(Action::Restart),
            _ => None,
        }
    }
}

impl TerminalApp {
    pub(super) fn listed_pane_action(
        &mut self,
        leaf: TabId,
        pane: u64,
        action: Action,
        context: &ComponentContext<Self>,
    ) {
        if self.tabs.get(leaf).and_then(AppTab::pane_id) != Some(pane) {
            return;
        }
        match action {
            Action::CopyAddress => self.copy_listed_ssh_address(leaf),
            Action::Restart(token) => {
                self.update(Message::RestartExited(ExitedPane { pane, token }), context)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_is_bound_to_the_exit_that_created_the_menu() {
        let live = Offer {
            pane: 7,
            restart: None,
        };
        let first = Offer {
            restart: Some(1),
            ..live
        };
        let second = Offer {
            restart: Some(2),
            ..live
        };
        assert_eq!(live.action(RESTART_EXITED_PANE), None);
        assert_eq!(first.action(RESTART_EXITED_PANE), Some(Action::Restart(1)));
        assert_ne!(first, second);
        assert_ne!(
            first.action(RESTART_EXITED_PANE),
            second.action(RESTART_EXITED_PANE)
        );
    }
}
