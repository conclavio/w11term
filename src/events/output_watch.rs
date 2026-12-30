//! Observations of bytes and completed lines from a live shell. Only the
//! session loop changes the watch, in order with data and connection events.
use super::Events;
use std::time::Duration;
use tokio::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputTrigger {
    NextOutput,
    QuietSeconds(u32),
    ProgramInput,
    ProgramFinish,
}

/// Recurring alerts are distinct from watches that fire once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AutomaticAlerts {
    pub matching_line: Option<MatchInterval>,
    pub failed_commands: bool,
    pub long_commands: Option<crate::options::LongCommandSeconds>,
    pub ssh_disconnects: bool,
}

/// Snapshot for the pane picker. Contains no command lines or search text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PaneWatches {
    pub output: Option<OutputTrigger>,
    pub matching_line: bool,
    pub command: bool,
    pub automatic: AutomaticAlerts,
}

impl PaneWatches {
    pub fn has_one_shot(self) -> bool {
        self.output.is_some() || self.matching_line || self.command
    }
}

/// A menu can stay open across an automatic reconnect or another watch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputWatch {
    generation: u64,
    revision: u64,
    trigger: Option<OutputTrigger>,
}

impl OutputWatch {
    pub(super) fn new(generation: u64) -> Self {
        Self {
            generation,
            revision: 0,
            trigger: None,
        }
    }

    pub fn trigger(self) -> Option<OutputTrigger> {
        self.trigger
    }

    fn change(&mut self, trigger: Option<OutputTrigger>) {
        self.trigger = trigger;
        self.revision += 1;
    }

    /// Observe the pane's reported state, never the program's free-form
    /// title or message. Repainting an existing request is not a new request.
    pub(super) fn observe_program(
        &mut self,
        before: Option<&wezterm_term::ProgramStatus>,
        after: Option<&wezterm_term::ProgramStatus>,
    ) -> Option<&'static str> {
        use wezterm_term::{ProgramBlockKind, ProgramState};
        let next = after?;
        if before.is_some_and(|old| old.state == next.state && old.kind == next.kind) {
            return None;
        }
        let status = match (self.trigger?, next.state) {
            (OutputTrigger::ProgramInput, ProgramState::Blocked) => match next.kind {
                Some(ProgramBlockKind::Permission) => "needs-approval",
                Some(ProgramBlockKind::Question) => "needs-answer",
                Some(ProgramBlockKind::Auth) => "needs-sign-in",
                None => "waiting",
            },
            (OutputTrigger::ProgramFinish, ProgramState::Done) => "done",
            (OutputTrigger::ProgramFinish, ProgramState::Error) => "error",
            _ => return None,
        };
        self.change(None);
        Some(status)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchInterval {
    TenSeconds,
    Minute,
    FiveMinutes,
}

impl MatchInterval {
    pub fn seconds(self) -> u64 {
        match self {
            Self::TenSeconds => 10,
            Self::Minute => 60,
            Self::FiveMinutes => 300,
        }
    }
}

/// Each successful arm, one-shot completion or cancellation advances the revision.
/// A stale Find button cannot cancel a newer watch or follow a reconnect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatchWatch {
    pub(super) generation: u64,
    pub(super) revision: u64,
    pub(super) repeat: Option<MatchInterval>,
}

impl MatchWatch {
    pub fn armed(self) -> bool {
        self.revision % 2 == 1
    }

    pub fn repeat(self) -> Option<MatchInterval> {
        self.repeat
    }
}

impl super::State {
    pub(super) fn pane_watches(&self) -> PaneWatches {
        let shell = self.command_watch.as_ref();
        PaneWatches {
            output: shell.and_then(|s| s.output.trigger()),
            matching_line: shell.is_some_and(|s| s.find.armed() && s.find.repeat.is_none()),
            command: shell.is_some_and(|s| s.armed.is_some()),
            automatic: AutomaticAlerts {
                matching_line: shell.and_then(|s| s.find.repeat),
                failed_commands: shell.is_some() && self.notify_failed_commands,
                long_commands: (shell.is_some() && self.notify_long_commands)
                    .then_some(self.long_command_seconds),
                ssh_disconnects: self.ssh_disconnect_watch != super::SshDisconnectWatch::Off,
            },
        }
    }
}

impl Events {
    pub fn pane_watches(&self) -> PaneWatches {
        self.state.lock().unwrap().pane_watches()
    }

    pub fn match_watch(&self) -> Option<MatchWatch> {
        self.state
            .lock()
            .unwrap()
            .command_watch
            .as_ref()
            .map(|shell| shell.find)
    }

    pub(crate) fn toggle_match_watch(
        &self,
        expected: MatchWatch,
        repeat: Option<MatchInterval>,
    ) -> Option<MatchWatch> {
        let mut state = self.state.lock().unwrap();
        let watch = &mut state.command_watch.as_mut()?.find;
        if *watch != expected {
            return None;
        }
        watch.revision += 1;
        watch.repeat = if watch.armed() { repeat } else { None };
        let changed = *watch;
        if let Some((_, _, inbox)) = &state.inbox {
            inbox.watches_changed();
        }
        Some(changed)
    }

    /// Return true only while the same recurring observer should continue.
    pub(crate) fn matched_line(
        &self,
        expected: MatchWatch,
        location: crate::search::MatchLocation,
    ) -> bool {
        let mut state = self.state.lock().unwrap();
        let Some(shell) = state.command_watch.as_mut() else {
            return false;
        };
        if !expected.armed() || shell.find != expected {
            return false;
        }
        if expected.repeat.is_none() {
            shell.find.revision += 1;
            if let Some((_, _, inbox)) = &state.inbox {
                inbox.watches_changed();
            }
        }
        Self::append_locked(
            &mut state,
            "pane-match",
            serde_json::json!({"connection": expected.generation}),
            super::EventLinks {
                matched_line: Some((expected.generation, location)),
                ..Default::default()
            },
        );
        drop(state);
        self.changed.notify_waiters();
        expected.repeat.is_some()
    }

    pub fn output_watch(&self) -> Option<OutputWatch> {
        self.state
            .lock()
            .unwrap()
            .command_watch
            .as_ref()
            .map(|shell| shell.output)
    }

    pub(crate) fn set_output_watch(&self, expected: OutputWatch, trigger: Option<OutputTrigger>) {
        let mut state = self.state.lock().unwrap();
        let Some(shell) = state.command_watch.as_mut() else {
            return;
        };
        if expected != shell.output || expected.trigger == trigger {
            return;
        }
        shell.quiet_deadline = match trigger {
            Some(OutputTrigger::QuietSeconds(seconds @ 1..=86_400)) => {
                Some(Instant::now() + Duration::from_secs(seconds.into()))
            }
            Some(OutputTrigger::QuietSeconds(_)) => return,
            _ => None,
        };
        shell.output.change(trigger);
        if let Some((_, _, inbox)) = &state.inbox {
            inbox.watches_changed();
        }
    }

    pub(crate) fn check_output_watch(&self, received: bool) {
        let mut state = self.state.lock().unwrap();
        let Some(shell) = state.command_watch.as_mut() else {
            return;
        };
        let generation = shell.generation;
        let (kind, data) = match shell.output.trigger {
            Some(OutputTrigger::NextOutput) if received => (
                "pane-output",
                serde_json::json!({ "connection": generation }),
            ),
            Some(OutputTrigger::QuietSeconds(seconds)) => {
                let now = Instant::now();
                if shell.quiet_deadline.is_none_or(|deadline| deadline > now) {
                    if received {
                        shell.quiet_deadline = Some(now + Duration::from_secs(seconds.into()));
                    }
                    return;
                }
                (
                    "pane-quiet",
                    serde_json::json!({ "connection": generation, "seconds": seconds }),
                )
            }
            _ => return,
        };
        shell.output.change(None);
        shell.quiet_deadline = None;
        if let Some((_, _, inbox)) = &state.inbox {
            inbox.watches_changed();
        }
        self.append(state, kind, data, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::Inbox;
    use OutputTrigger::*;

    fn make() -> (Events, Inbox) {
        let events = Events::default();
        events.command_stream(Some(1));
        events.notification_stream(Some(1));
        let inbox = Inbox::new(|| {});
        events.connect_inbox(42, "test", &inbox);
        (events, inbox)
    }

    #[test]
    fn automatic_alerts_refresh_live_searches_and_stay_separate_from_one_shot_watches() {
        use crate::events::CommandNotification;
        let (events, inbox) = make();
        inbox.acknowledge_wake();
        events.set_command_notification(1, CommandNotification::Failed, true);
        assert!(inbox.acknowledge_wake().watches_changed);
        events.set_command_notification(1, CommandNotification::Failed, true);
        assert!(!inbox.acknowledge_wake().watches_changed);
        events.set_long_command_notifications(1, true);
        assert!(inbox.acknowledge_wake().watches_changed);
        events.set_ssh_disconnect_notifications(true);
        assert!(inbox.acknowledge_wake().watches_changed);
        let watches = events.pane_watches();
        assert!(!watches.has_one_shot());
        assert_eq!(
            watches.automatic,
            AutomaticAlerts {
                matching_line: None,
                failed_commands: true,
                long_commands: Some(Default::default()),
                ssh_disconnects: true,
            }
        );
        events.command_stream(None);
        assert!(inbox.acknowledge_wake().watches_changed);
        assert_eq!(
            events.pane_watches().automatic,
            AutomaticAlerts {
                ssh_disconnects: true,
                ..Default::default()
            }
        );
        events.command_stream(Some(2));
        events.set_long_command_notifications(1, false);
        assert_eq!(events.pane_watches(), watches);
        events.set_command_watch(true);
        assert!(events.pane_watches().has_one_shot());
        assert_eq!(events.pane_watches().automatic, watches.automatic);
        assert_eq!(inbox.unread_count(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn picker_snapshots_combine_watches_and_signal_changes_without_polling() {
        let (events, inbox) = make();
        inbox.acknowledge_wake();
        events.set_command_watch(true);
        events.toggle_match_watch(events.match_watch().unwrap(), None);
        events.set_output_watch(events.output_watch().unwrap(), Some(NextOutput));
        assert!(inbox.acknowledge_wake().watches_changed);
        assert!(!inbox.acknowledge_wake().watches_changed);
        assert_eq!(
            events.pane_watches(),
            PaneWatches {
                output: Some(NextOutput),
                command: true,
                matching_line: true,
                automatic: AutomaticAlerts::default(),
            }
        );
        events.check_output_watch(true);
        assert!(inbox.acknowledge_wake().watches_changed);
        assert_eq!(events.pane_watches().output, None);
        assert!(events.pane_watches().matching_line);
        events.command_stream(Some(2));
        assert!(inbox.acknowledge_wake().watches_changed);
        assert_eq!(events.pane_watches(), PaneWatches::default());
    }

    #[test]
    fn program_watches_fire_once_on_a_new_state_and_omit_terminal_fields() {
        use wezterm_term::{ProgramBlockKind::*, ProgramState::*, ProgramStatus, Progress};
        for (trigger, state, kind, outcome, message) in [
            (
                ProgramInput,
                Blocked,
                Some(Permission),
                "needs-approval",
                "Program needs approval",
            ),
            (
                ProgramInput,
                Blocked,
                Some(Question),
                "needs-answer",
                "Program needs an answer",
            ),
            (
                ProgramInput,
                Blocked,
                Some(Auth),
                "needs-sign-in",
                "Program needs sign-in",
            ),
            (
                ProgramInput,
                Blocked,
                None,
                "waiting",
                "Program needs input",
            ),
            (ProgramFinish, Done, None, "done", "Program finished"),
            (
                ProgramFinish,
                Error,
                None,
                "error",
                "Program reported an error",
            ),
        ] {
            let (events, inbox) = make();
            let report = |progress| {
                Some(std::sync::Arc::new(ProgramStatus {
                    state,
                    kind,
                    progress,
                    app: Some("private app".into()),
                    title: Some("private title".into()),
                    message: Some("private message".into()),
                }))
            };
            events.set_terminal_activity(Progress::None, report(None));
            let stale = events.output_watch().unwrap();
            events.set_output_watch(stale, Some(trigger));
            events.check_output_watch(true);
            events.set_terminal_activity(Progress::None, report(Some(30)));
            events.set_terminal_activity(Progress::Paused(40), None);
            assert!(events.since(0).events.is_empty());
            assert_eq!(events.pane_watches().output, Some(trigger));
            inbox.acknowledge_wake();
            events.set_terminal_activity(Progress::None, report(None));
            let wake = inbox.acknowledge_wake();
            assert!(wake.activity_changed && wake.watches_changed && wake.flash_taskbar);
            events.set_output_watch(stale, Some(trigger));
            events.set_terminal_activity(Progress::None, None);
            events.set_terminal_activity(Progress::None, report(None));
            assert_eq!(events.pane_watches().output, None);
            let batch = events.since(0);
            assert_eq!(batch.events.len(), 1);
            assert_eq!(batch.events[0].kind, "pane-program");
            assert_eq!(
                batch.events[0].data,
                serde_json::json!({"connection": 1, "status": outcome})
            );
            assert_eq!(inbox.unread_count(), 1);
            assert_eq!(inbox.rows()[0].message, message);
        }
    }

    #[test]
    fn program_watch_is_scoped_to_the_current_connection_and_its_trigger() {
        use wezterm_term::{ProgramState::*, ProgramStatus, Progress};
        let (events, inbox) = make();
        let report = |state| {
            events.set_terminal_activity(
                Progress::None,
                Some(std::sync::Arc::new(ProgramStatus {
                    state,
                    kind: None,
                    progress: None,
                    app: None,
                    title: None,
                    message: None,
                })),
            )
        };
        events.set_output_watch(events.output_watch().unwrap(), Some(ProgramFinish));
        report(Blocked);
        assert_eq!(events.pane_watches().output, Some(ProgramFinish));
        events.set_output_watch(events.output_watch().unwrap(), Some(ProgramInput));
        report(Done);
        assert_eq!(events.pane_watches().output, Some(ProgramInput));
        let old = events.output_watch().unwrap();
        events.command_stream(None);
        events.command_stream(Some(2));
        events.set_output_watch(old, Some(ProgramInput));
        report(Blocked);
        events.set_output_watch(events.output_watch().unwrap(), Some(ProgramFinish));
        events.set_output_watch(events.output_watch().unwrap(), None);
        report(Error);
        assert!(events.since(0).events.is_empty());
        assert_eq!(inbox.unread_count(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn quiet_time_moves_only_for_received_bytes_and_shares_the_kitty_deadline() {
        let (events, inbox) = make();
        events.set_output_watch(events.output_watch().unwrap(), Some(QuietSeconds(10)));
        let armed = events.output_watch();
        events.kitty_notification(b"i=temporary:w=100", b"Short notice");
        assert_eq!(
            events.notification_schedule(),
            (Some(Instant::now() + Duration::from_millis(100)), true)
        );
        tokio::time::advance(Duration::from_secs(7)).await;
        events.check_output_watch(false);
        events.expire_notifications();
        assert!(inbox.rows().is_empty());
        assert_eq!(
            events.notification_schedule().0,
            Some(Instant::now() + Duration::from_secs(3))
        );
        events.check_output_watch(true);
        assert_eq!(events.output_watch(), armed);
        tokio::time::advance(Duration::from_secs(9)).await;
        events.check_output_watch(false);
        assert!(inbox.rows().is_empty());
        tokio::time::advance(Duration::from_secs(1)).await;
        events.check_output_watch(false);
        events.check_output_watch(true);
        assert_eq!(events.notification_schedule(), (None, false));
        assert_eq!(inbox.rows().len(), 1);
        assert_eq!(inbox.rows()[0].message, "No terminal output for 10 seconds");
        assert!(inbox.acknowledge_wake().flash_taskbar);
        let last = events.since(0).events.pop().unwrap();
        assert_eq!(last.kind, "pane-quiet");
        assert_eq!(last.data["seconds"], 10);
    }

    #[test]
    fn a_cancelled_replaced_or_reconnected_watch_cannot_fire_or_be_rearmed_by_a_stale_action() {
        let (events, inbox) = make();
        let initial = events.output_watch().unwrap();
        events.set_output_watch(initial, Some(NextOutput));
        let first = events.output_watch().unwrap();
        events.set_output_watch(first, None);
        events.set_output_watch(initial, Some(NextOutput));
        events.check_output_watch(true);
        assert!(inbox.rows().is_empty());
        events.set_output_watch(events.output_watch().unwrap(), Some(QuietSeconds(10)));
        events.command_stream(None);
        assert!(events.output_watch().is_none());
        assert_eq!(events.notification_schedule(), (None, false));
        events.command_stream(Some(2));
        events.set_output_watch(initial, Some(NextOutput));
        assert_eq!(events.output_watch().unwrap().trigger(), None);
        events.set_output_watch(events.output_watch().unwrap(), Some(NextOutput));
        events.set_output_watch(first, None);
        events.check_output_watch(false);
        assert!(inbox.rows().is_empty());
        events.check_output_watch(true);
        events.check_output_watch(true);
        assert_eq!(inbox.rows().len(), 1);
        let batch = events.since(0);
        assert_eq!(batch.events.len(), 1);
        assert_eq!(batch.events[0].kind, "pane-output");
        assert_eq!(batch.events[0].data, serde_json::json!({"connection": 2}));
    }
}
