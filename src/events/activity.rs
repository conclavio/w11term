//! Pane activity shared by the Windows UI and the control pipe. Free-form
//! program titles and messages belong only to the local tooltip.
use serde::Serialize;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ActivityKind {
    Waiting,
    Working,
    Paused,
    Error,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
