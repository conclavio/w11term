//! Session actions shared by tab headers and disclosed sidebar panes.
use super::*;
use w11term::events::{PendingSshAttempt, PendingSshRetry};

// An exit, attempt or retry wait can expire before WinUI delivers the click.
// Titles do not affect the identity of the offered actions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Offer {
    pub(super) pane: u64,
    directory: Option<Arc<directory_split::Origin>>,
    restart: Option<u64>,
    attempt: Option<PendingSshAttempt>,
    retry: Option<PendingSshRetry>,
    ssh_disconnects: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    CopyAddress,
    CopyDirectory(Arc<directory_split::Origin>),
    OpenDirectory(Arc<directory_split::Origin>),
    Restart(u64),
    Stop(PendingSshAttempt),
    Retry(PendingSshRetry),
    SshDisconnects(bool),
}

impl Offer {
    pub(super) fn capture(live: &LiveTab) -> Self {
        let snapshot = live.session.events.connection_snapshot();
        Self {
            pane: live.session.pane_id,
            directory: live.copyable_directory().map(Arc::new),
            restart: snapshot.restart_token,
            attempt: snapshot.attempt,
            retry: snapshot.retry,
            ssh_disconnects: attention::ssh_disconnects(live),
        }
    }

    pub(super) fn append(&self, live: &LiveTab, items: &mut Vec<MenuItem>) {
        if live.quick_connect_address().is_some() {
            items.push(MenuItem::item("copy-address", live_profile::COPY_ADDRESS));
        }
        if let Some(origin) = &self.directory {
            items.push(MenuItem::item(
                "copy-directory",
                KeyAction::CopyCurrentDirectory.binding().label,
            ));
            items.push(command_menu_item(
                "open-directory",
                origin.open_folder_label(),
                !live.dialog_open()
                    && (!matches!(live.source, Source::Ssh(_)) || live.files.can_reveal_path()),
            ));
        }
        if self.restart.is_some() {
            items.push(MenuItem::item("restart-exited", RESTART_EXITED_PANE));
        }
        if self.retry.is_some() {
            items.push(MenuItem::item("retry-ssh-now", RETRY_SSH_NOW));
        }
        if self.attempt.is_some() {
            items.push(MenuItem::item("stop-ssh-attempt", STOP_SSH_ATTEMPT));
        }
        if let Some(enabled) = self.ssh_disconnects {
            items.push(attention::ssh_disconnect_item(enabled));
        }
    }

    pub(super) fn action(&self, label: &str) -> Option<Action> {
        match label {
            live_profile::COPY_ADDRESS => Some(Action::CopyAddress),
            label if label == KeyAction::CopyCurrentDirectory.binding().label => {
                self.directory.clone().map(Action::CopyDirectory)
            }
            label
                if let Some(origin) = &self.directory
                    && origin.open_folder_label() == label =>
            {
                Some(Action::OpenDirectory(origin.clone()))
            }
            RESTART_EXITED_PANE => self.restart.map(Action::Restart),
            STOP_SSH_ATTEMPT => self.attempt.map(Action::Stop),
            RETRY_SSH_NOW => self.retry.map(Action::Retry),
            label
                if let Some(enabled) =
                    attention::notification_toggle(label, attention::SSH_DISCONNECTS) =>
            {
                (self.ssh_disconnects == Some(!enabled)).then_some(Action::SshDisconnects(enabled))
            }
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
        let Some(AppTab {
            page: Page::Terminal(live),
            ..
        }) = self.tabs.get(leaf)
        else {
            return;
        };
        if live.session.pane_id != pane {
            return;
        }
        match action {
            Action::CopyAddress => self.copy_listed_ssh_address(leaf),
            Action::CopyDirectory(origin) => {
                self.copy_listed_directory(leaf, Arc::unwrap_or_clone(origin), context)
            }
            Action::OpenDirectory(origin) => self.open_listed_directory(leaf, &origin, context),
            Action::Restart(token) => {
                self.update(Message::RestartExited(ExitedPane { pane, token }), context)
            }
            Action::Stop(token) => {
                live.session.events.cancel_ssh_attempt(token);
            }
            Action::Retry(token) => {
                live.session.events.retry_ssh_now(token);
            }
            Action::SshDisconnects(enabled) => {
                // Apply the choice shown in the menu once, even if a second
                // surface has already made the same change in the meantime.
                if matches!(live.source, Source::Ssh(_)) {
                    live.session
                        .events
                        .set_ssh_disconnect_notifications(enabled);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_actions_retain_the_path_and_login_offered_by_the_menu() {
        let label = KeyAction::CopyCurrentDirectory.binding().label;
        let empty = Offer {
            pane: 4,
            directory: None,
            restart: None,
            attempt: None,
            retry: None,
            ssh_disconnects: None,
        };
        assert_eq!(empty.action(label), None);
        assert_eq!(empty.action(directory_split::OPEN_FILES_HERE), None);
        let directory =
            |generation, path| Arc::new(directory_split::Origin::listing(4, generation, path, 1));
        let offered = Offer {
            directory: Some(directory(2, "/work")),
            ..empty
        };
        let action = offered.action(label);
        assert_eq!(action, Some(Action::CopyDirectory(directory(2, "/work"))));
        assert_ne!(action, Some(Action::CopyDirectory(directory(3, "/work"))));
        assert_ne!(action, Some(Action::CopyDirectory(directory(2, "/tmp"))));
        let open = offered.action(directory_split::OPEN_FILES_HERE);
        assert_eq!(open, Some(Action::OpenDirectory(directory(2, "/work"))));
        assert_ne!(open, Some(Action::OpenDirectory(directory(3, "/work"))));
        assert_ne!(open, Some(Action::OpenDirectory(directory(2, "/tmp"))));
        assert_eq!(offered.action(directory_split::OPEN_EXPLORER), None);
    }

    #[test]
    fn each_wait_expires_independently_of_its_parent_login_attempt() {
        use std::num::NonZeroU64;
        let attempt = PendingSshAttempt::from(NonZeroU64::new(1).unwrap());
        let retry = PendingSshRetry::from(NonZeroU64::new(7).unwrap());
        let next = PendingSshRetry::from(NonZeroU64::new(8).unwrap());
        let waiting = Offer {
            pane: 4,
            directory: None,
            restart: None,
            attempt: Some(attempt),
            retry: Some(retry),
            ssh_disconnects: Some(false),
        };
        let connecting = Offer {
            retry: None,
            ..waiting.clone()
        };
        let later = Offer {
            retry: Some(next),
            ..waiting.clone()
        };
        assert_eq!(waiting.action(RETRY_SSH_NOW), Some(Action::Retry(retry)));
        assert_eq!(connecting.action(RETRY_SSH_NOW), None);
        assert_eq!(
            connecting.action(STOP_SSH_ATTEMPT),
            Some(Action::Stop(attempt))
        );
        assert_eq!(later.action(RETRY_SSH_NOW), Some(Action::Retry(next)));
        assert_ne!(later, waiting);
        assert_eq!(later.action(RESTART_EXITED_PANE), None);
    }

    #[test]
    fn disconnect_menu_captures_the_requested_state_only_for_ssh() {
        let local = Offer {
            pane: 7,
            directory: None,
            restart: None,
            attempt: None,
            retry: None,
            ssh_disconnects: None,
        };
        let off = Offer {
            ssh_disconnects: Some(false),
            ..local.clone()
        };
        let on = Offer {
            ssh_disconnects: Some(true),
            ..off.clone()
        };
        let arm = "Notify on SSH disconnect: Off";
        let disarm = "Notify on SSH disconnect: On";
        assert_eq!(local.action(arm), None);
        assert_eq!(off.action(arm), Some(Action::SshDisconnects(true)));
        assert_eq!(off.action(disarm), None);
        assert_eq!(on.action(disarm), Some(Action::SshDisconnects(false)));
        assert_eq!(on.action(arm), None);
        assert_ne!(off, on);
    }

    #[test]
    fn restart_is_bound_to_the_exit_that_created_the_menu() {
        let live = Offer {
            pane: 7,
            directory: None,
            restart: None,
            attempt: None,
            retry: None,
            ssh_disconnects: None,
        };
        assert_eq!(live.action(STOP_SSH_ATTEMPT), None);
        assert_eq!(live.action(RETRY_SSH_NOW), None);
        let first = Offer {
            restart: Some(1),
            ..live.clone()
        };
        let second = Offer {
            restart: Some(2),
            ..live.clone()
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
