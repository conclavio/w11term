//! Recover SSH shells from a status search without activating their windows.
use super::*;
use w11term::events::{PendingSshRetry, SshConnectionPhase, SshConnectionSnapshot};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Action {
    Restart(u64),
    Retry(PendingSshRetry),
}

impl Action {
    pub(super) fn available(session: &SshConnectionSnapshot) -> Option<Self> {
        use SshConnectionPhase::*;
        match session.phase.as_ref()? {
            Disconnected | Stopped | Failed(_) if session.attempt.is_none() => {
                session.restart_token.map(Self::Restart)
            }
            Reconnecting { .. } => session.retry.map(Self::Retry),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Recovery {
    window: Option<u64>,
    group: TabId,
    pub(super) pane: u64,
    action: Action,
}

impl Choice {
    fn recovery_target(&self, mode: Mode) -> Option<Recovery> {
        if mode != Mode::Focus || !self.ssh || self.connection.is_none() {
            return None;
        }
        Some(Recovery {
            window: self.window,
            group: self.group,
            pane: self.pane,
            action: self.recovery?,
        })
    }

    pub(super) fn restart_target(&self, mode: Mode) -> Option<Recovery> {
        self.recovery_target(mode)
            .filter(|t| matches!(t.action, Action::Restart(_)))
    }

    pub(super) fn recovery_button(
        &self,
        mode: Mode,
        launch: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let target = self.recovery_target(mode)?;
        let launch = launch.clone();
        let label = match target.action {
            Action::Restart(_) => format!("Reconnect SSH pane {}", self.pane),
            Action::Retry(_) => format!("Retry SSH pane {} now", self.pane),
        };
        Some(
            title_tools::button(&label)
                .grid_column(1)
                .width(32.0)
                .height(32.0)
                .on_click(ctx.callback(move |_| Message::PickerRecoverSsh(launch.clone(), target)))
                .content(FontIcon::new().glyph("\u{e72c}"))
                .tooltip_with(title_tools::below(format!(
                    "{label} · {}",
                    self.destination
                ))),
        )
    }
}

impl TerminalApp {
    pub(in crate::app) fn recover_picker_ssh(
        &mut self,
        launch: &Arc<()>,
        target: Recovery,
        ctx: &ComponentContext<Self>,
    ) {
        if !self
            .picker
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(&p.launch, launch) && p.mode == Mode::Focus)
        {
            return;
        }
        // A live filter may have removed this row or replaced its retry delay.
        // Resolve the clicked row, never the current highlight or row number.
        self.refresh_window_pane_search(ctx);
        if self.picker.as_ref().is_some_and(|p| {
            p.matches
                .iter()
                .any(|row| row.recovery_target(p.mode) == Some(target))
        }) {
            self.dispatch_picker_recovery(target, None, ctx);
        }
        self.focus_picker_input(0, ctx);
    }

    pub(super) fn dispatch_picker_recovery(
        &mut self,
        target: Recovery,
        permits: Option<Arc<tokio::sync::Semaphore>>,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some(window) = target.window {
            tab_windows::send_to_window(window, Message::RunPickerRecovery(target, permits));
        } else {
            self.run_picker_recovery(target, permits, ctx);
        }
    }

    pub(in crate::app) fn run_picker_recovery(
        &mut self,
        target: Recovery,
        permits: Option<Arc<tokio::sync::Semaphore>>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(leaf) = self.tab_for_pane(target.pane) else {
            return;
        };
        let Some(Page::Terminal(live)) = self.tabs.get(leaf).map(|tab| &tab.page) else {
            return;
        };
        if target
            .window
            .is_some_and(|id| id != self.registry.window_id())
            || self.tabs.group_id(leaf) != Some(target.group)
            || !live.session.is_direct_ssh_shell()
            || live.device_busy
            || live.browsing_sessions()
            || live.session.prompts.current().is_some()
            || Action::available(&live.session.events.connection_snapshot()) != Some(target.action)
        {
            return;
        }
        let pane = target.pane;
        match target.action {
            Action::Restart(token) => {
                self.request_pane_restart(ExitedPane { pane, token }, permits)
            }
            Action::Retry(token) if permits.is_none() => {
                self.listed_pane_action(leaf, pane, pane_menu::Action::Retry(token), ctx);
            }
            Action::Retry(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU64;

    #[test]
    fn ssh_recovery_needs_a_settled_exit_or_the_current_retry_wait() {
        let mut snapshot = SshConnectionSnapshot::default();
        assert_eq!(Action::available(&snapshot), None);
        snapshot.phase = Some(SshConnectionPhase::Disconnected);
        assert_eq!(Action::available(&snapshot), None);
        snapshot.restart_token = Some(22);
        for phase in [
            SshConnectionPhase::Disconnected,
            SshConnectionPhase::Stopped,
            SshConnectionPhase::Failed("test".into()),
        ] {
            snapshot.phase = Some(phase);
            assert_eq!(Action::available(&snapshot), Some(Action::Restart(22)));
        }
        snapshot.attempt = Some(NonZeroU64::new(3).unwrap().into());
        assert_eq!(Action::available(&snapshot), None);
        snapshot.restart_token = None;
        snapshot.phase = Some(SshConnectionPhase::Reconnecting { attempt: Some(2) });
        assert_eq!(Action::available(&snapshot), None);
        let retry = NonZeroU64::new(42).unwrap().into();
        snapshot.retry = Some(retry);
        assert_eq!(Action::available(&snapshot), Some(Action::Retry(retry)));
        snapshot.phase = Some(SshConnectionPhase::Connected);
        assert_eq!(Action::available(&snapshot), None);
    }

    #[test]
    fn ssh_recovery_is_scoped_to_the_original_search_row_and_attempt() {
        let mut entry = super::super::tests::row(3, "Build", "Build", "ops@host:22");
        entry.recovery = Some(Action::Restart(2));
        assert!(entry.recovery_target(Mode::Focus).is_none());
        entry.connection = Some(ssh_status::Status::new(SshConnectionPhase::Stopped, None));
        entry.window = Some(7);
        let offer = entry.recovery_target(Mode::Focus).unwrap();
        assert!(
            entry
                .recovery_target(Mode::Destination { source: 1 })
                .is_none()
        );
        assert!(entry.recovery_target(Mode::HostRoster(1)).is_none());
        entry.title = "Changed".into();
        assert_eq!(entry.recovery_target(Mode::Focus), Some(offer));
        entry.recovery = Some(Action::Restart(3));
        assert_ne!(entry.recovery_target(Mode::Focus), Some(offer));
        entry.recovery = Some(offer.action);
        entry.window = None;
        assert_ne!(entry.recovery_target(Mode::Focus), Some(offer));
        entry.window = offer.window;
        entry.group += 1;
        assert_ne!(entry.recovery_target(Mode::Focus), Some(offer));
        entry.group = offer.group;
        entry.pane += 1;
        assert_ne!(entry.recovery_target(Mode::Focus), Some(offer));
    }
}
