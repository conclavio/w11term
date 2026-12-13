//! Pane activity shared by the Windows UI and the control pipe. Free-form
//! program titles and messages belong only to the local tooltip.
use super::Events;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use tokio::time::Instant;
use wezterm_term::{ProgramBlockKind, ProgramState, ProgramStatus, Progress};

// Use Explorer's own grouping order for splits within a tab and tabs within a window.
pub fn most_important(left: Progress, right: Progress) -> Progress {
    fn priority(progress: Progress) -> (u8, u8) {
        match progress {
            Progress::Error(value) => (0, value),
            Progress::Paused(value) => (1, value),
            Progress::Percentage(value) => (2, value),
            Progress::Indeterminate => (3, 0),
            Progress::None => (4, 0),
        }
    }
    if priority(right) < priority(left) {
        right
    } else {
        left
    }
}

pub fn program_progress(status: &ProgramStatus) -> Progress {
    match status.state {
        ProgramState::Idle | ProgramState::Done => Progress::None,
        ProgramState::Working => status
            .progress
            .map_or(Progress::Indeterminate, Progress::Percentage),
        ProgramState::Blocked => Progress::Paused(status.progress.unwrap_or(100)),
        ProgramState::Error => Progress::Error(100),
    }
}

pub fn prefer_program(status: &ProgramStatus, legacy: Progress) -> bool {
    let progress = program_progress(status);
    legacy == Progress::None || most_important(progress, legacy) == progress
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActivityKind {
    Waiting,
    Working,
    Paused,
    Error,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestKind {
    Permission,
    Question,
    Auth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Report {
    pub state: ActivityKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<RequestKind>,
}

impl Report {
    pub fn from_reports(legacy: Progress, program: Option<&ProgramStatus>) -> Option<Self> {
        match program.filter(|status| prefer_program(status, legacy)) {
            Some(status) => Self::from_program(status),
            None => Self::from_progress(legacy),
        }
    }

    pub fn from_progress(progress: Progress) -> Option<Self> {
        let (state, percent) = match progress {
            Progress::None => return None,
            Progress::Indeterminate => (ActivityKind::Working, None),
            Progress::Percentage(n) => (ActivityKind::Working, Some(n)),
            Progress::Paused(n) => (ActivityKind::Paused, Some(n)),
            Progress::Error(n) => (ActivityKind::Error, Some(n)),
        };
        Some(Self {
            state,
            percent,
            request: None,
        })
    }

    pub fn from_program(status: &ProgramStatus) -> Option<Self> {
        let state = match status.state {
            ProgramState::Idle => return None,
            ProgramState::Working => ActivityKind::Working,
            ProgramState::Done => ActivityKind::Done,
            ProgramState::Error => ActivityKind::Error,
            ProgramState::Blocked => ActivityKind::Waiting,
        };
        let request =
            status
                .kind
                .filter(|_| state == ActivityKind::Waiting)
                .map(|kind| match kind {
                    ProgramBlockKind::Permission => RequestKind::Permission,
                    ProgramBlockKind::Question => RequestKind::Question,
                    ProgramBlockKind::Auth => RequestKind::Auth,
                });
        // Explorer uses 100 for some missing progress values. Keep actual
        // reports distinct from those taskbar-only placeholders.
        Some(Self {
            state,
            percent: status.progress,
            request,
        })
    }
}

pub fn validate_wait(
    pane: u64,
    state: Option<ActivityKind>,
    request: Option<RequestKind>,
    after: Option<u64>,
    timeout: u64,
) -> Result<()> {
    ensure!(pane > 0, "provide a positive --pane ID");
    ensure!(
        state.is_some() || after.is_some(),
        "provide --state or --after-activity"
    );
    ensure!(
        request.is_none() || state == Some(ActivityKind::Waiting),
        "--request requires --state waiting"
    );
    ensure!(
        (1..=3600).contains(&timeout),
        "wait timeout must be 1..=3600 seconds"
    );
    Ok(())
}

/// Only transitions of the public report consume history. The pane's general
/// event journal stays independent of high-frequency progress updates.
const CAPACITY: usize = 128;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub id: u64,
    pub report: Option<Report>,
}

#[derive(Debug, Default)]
pub(super) struct History {
    current: Snapshot,
    changes: VecDeque<Snapshot>,
    connected_before: bool,
    start: u64,
}

impl History {
    pub(super) fn connected(&mut self) {
        if self.connected_before {
            self.changes.clear();
            self.current.id += 1;
            self.current.report = None;
            self.start = self.current.id;
        }
        self.connected_before = true;
    }

    pub(super) fn update(&mut self, report: Option<Report>) -> bool {
        if self.current.report == report {
            return false;
        }
        self.current = Snapshot {
            id: self.current.id + 1,
            report,
        };
        if self.changes.len() == CAPACITY {
            self.changes.pop_front();
        }
        self.changes.push_back(self.current);
        true
    }

    fn find(
        &self,
        after: Option<u64>,
        state: Option<ActivityKind>,
        request: Option<RequestKind>,
    ) -> Result<Option<Snapshot>> {
        let matches = |snapshot: &Snapshot| {
            state.is_none_or(|kind| snapshot.report.is_some_and(|r| r.state == kind))
                && request.is_none_or(|kind| snapshot.report.and_then(|r| r.request) == Some(kind))
        };
        let Some(after) = after else {
            return Ok(matches(&self.current).then_some(self.current));
        };
        ensure!(
            after <= self.current.id,
            "activity cursor is ahead of this pane"
        );
        ensure!(
            after >= self.start,
            "activity cursor belongs to an earlier connection"
        );
        let count = self.current.id - after;
        ensure!(
            count <= self.changes.len() as u64,
            "activity history expired; read list for a fresh activity_id"
        );
        Ok(self
            .changes
            .iter()
            .skip(self.changes.len() - count as usize)
            .find(|item| matches(item))
            .copied())
    }
}

impl Events {
    pub(crate) fn activity_snapshot(&self) -> Snapshot {
        self.state.lock().unwrap().activity.current
    }

    pub(crate) async fn wait_for_activity(
        &self,
        state: Option<ActivityKind>,
        request: Option<RequestKind>,
        mut after: Option<u64>,
        expected: Option<u64>,
        deadline: Instant,
    ) -> Result<(u64, Snapshot)> {
        let generation = {
            let pane = self.state.lock().unwrap();
            ensure!(!pane.restart_closed, "pane is closed");
            let generation = pane.connected_generation.ok_or_else(|| {
                anyhow::anyhow!("wait-for-activity requires a connected SSH or local pane")
            })?;
            ensure!(
                expected.is_none_or(|n| n == generation),
                "pane connection changed"
            );
            generation
        };
        loop {
            // Register before checking the state so a brief transition followed
            // by a clear cannot be lost between the check and the await.
            let changed = self.activity_changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let pane = self.state.lock().unwrap();
                ensure!(!pane.restart_closed, "pane is closed");
                ensure!(
                    pane.connected_generation == Some(generation),
                    "pane connection changed"
                );
                if let Some(snapshot) = pane.activity.find(after, state, request)? {
                    return Ok((generation, snapshot));
                }
                after = Some(pane.activity.current.id);
            }
            ensure!(Instant::now() < deadline, "wait-for-activity timed out");
            tokio::select! {
                _ = tokio::time::timeout_at(deadline, changed) => {},
                _ = self.terminal_connection_changed(generation) => {},
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{sync::Arc, time::Duration};

    fn deadline() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    #[tokio::test(start_paused = true)]
    async fn current_state_and_transition_cursor_preserve_a_brief_request_and_its_clear() {
        let events = Events::default();
        events.terminal_connected(7, true);
        events.set_terminal_activity(Progress::Percentage(12), None);
        let working = events.activity_snapshot();
        let (generation, snapshot) = events
            .wait_for_activity(Some(ActivityKind::Working), None, None, Some(7), deadline())
            .await
            .unwrap();
        assert_eq!((generation, snapshot), (7, working));
        let blocked = |kind| {
            Some(Arc::new(ProgramStatus {
                state: ProgramState::Blocked,
                kind: Some(kind),
                progress: None,
                app: None,
                title: None,
                message: Some("sensitive".into()),
            }))
        };
        let started = Instant::now();
        let (result, ()) = tokio::join!(biased;
            events.wait_for_activity(Some(ActivityKind::Waiting), Some(RequestKind::Permission), Some(working.id), None, deadline()),
            async {
                tokio::time::sleep(Duration::from_secs(1)).await;
                events.set_terminal_activity(Progress::Percentage(12), None);
                events.set_terminal_activity(Progress::None, blocked(ProgramBlockKind::Auth));
                events.set_terminal_activity(Progress::None, blocked(ProgramBlockKind::Permission));
                events.set_terminal_activity(Progress::None, None);
            }
        );
        let (generation, snapshot) = result.unwrap();
        assert_eq!(started.elapsed(), Duration::from_secs(1));
        assert_eq!(generation, 7);
        assert_eq!(snapshot.id, working.id + 2);
        assert_eq!(
            snapshot.report.unwrap().request,
            Some(RequestKind::Permission)
        );
        let (_, clear) = events
            .wait_for_activity(None, None, Some(snapshot.id), None, deadline())
            .await
            .unwrap();
        assert_eq!(clear.report, None);
        assert_eq!(clear.id, snapshot.id + 1);
        assert_eq!(
            events.cursor(),
            1,
            "only the SSH lifecycle entered the journal"
        );
        let timeout = events
            .wait_for_activity(Some(ActivityKind::Waiting), None, None, None, deadline())
            .await
            .unwrap_err();
        assert_eq!(timeout.to_string(), "wait-for-activity timed out");
    }

    #[tokio::test(start_paused = true)]
    async fn activity_waits_reject_missing_and_replaced_connections_and_invalid_cursors() {
        let events = Events::default();
        let wait = |after, generation| {
            events.wait_for_activity(
                Some(ActivityKind::Error),
                None,
                after,
                generation,
                deadline(),
            )
        };
        assert!(wait(None, None).await.is_err());
        events.terminal_connected(1, false);
        assert!(wait(None, Some(2)).await.is_err());
        assert!(
            wait(Some(1), None)
                .await
                .unwrap_err()
                .to_string()
                .contains("ahead")
        );
        for n in 0..=CAPACITY {
            events.set_terminal_activity(Progress::Percentage((n % 100) as u8), None);
        }
        assert!(
            wait(Some(0), None)
                .await
                .unwrap_err()
                .to_string()
                .contains("expired")
        );
        assert_eq!(
            events
                .wait_for_activity(None, None, Some(1), None, deadline())
                .await
                .unwrap()
                .1
                .id,
            2
        );
        let before = events.activity_snapshot().id;
        let (result, ()) = tokio::join!(biased; wait(Some(before), None), async {
            events.pane_exited(1, None, true);
            events.terminal_connected(2, false);
            events.set_terminal_activity(Progress::Error(55), None);
        });
        assert_eq!(result.unwrap_err().to_string(), "pane connection changed");
        assert!(
            wait(Some(before), None)
                .await
                .unwrap_err()
                .to_string()
                .contains("earlier connection")
        );
        assert_eq!(wait(None, Some(2)).await.unwrap().0, 2);
        events.close_restart();
        assert!(wait(None, None).await.is_err());
    }

    #[test]
    fn activity_exposes_only_the_reported_percent_and_structured_state() {
        let mut status = ProgramStatus {
            state: ProgramState::Blocked,
            kind: Some(ProgramBlockKind::Permission),
            progress: None,
            app: Some("private".into()),
            title: Some("private".into()),
            message: Some("private".into()),
        };
        fn wire(legacy: Progress, report: Option<&ProgramStatus>) -> serde_json::Value {
            json!(Report::from_reports(legacy, report))
        }
        assert_eq!(
            wire(Progress::Percentage(10), Some(&status)),
            json!({"state":"waiting","request":"permission"})
        );
        assert_eq!(
            wire(Progress::Error(0), Some(&status)),
            json!({"state":"error","percent":0})
        );
        status.kind = Some(ProgramBlockKind::Auth);
        status.progress = Some(63);
        assert_eq!(
            wire(Progress::None, Some(&status)),
            json!({"state":"waiting","request":"auth","percent":63})
        );
        status.kind = Some(ProgramBlockKind::Question);
        status.progress = None;
        assert_eq!(
            wire(Progress::None, Some(&status)),
            json!({"state":"waiting","request":"question"})
        );
        status.state = ProgramState::Error;
        assert_eq!(
            wire(Progress::None, Some(&status)),
            json!({"state":"error"})
        );
        status.state = ProgramState::Done;
        assert_eq!(wire(Progress::None, Some(&status)), json!({"state":"done"}));
        assert_eq!(
            wire(Progress::Indeterminate, None),
            json!({"state":"working"})
        );
        assert_eq!(
            wire(Progress::Paused(68), None),
            json!({"state":"paused","percent":68})
        );
        assert!(Report::from_reports(Progress::None, None).is_none());
    }
}
