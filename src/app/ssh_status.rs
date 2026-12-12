//! Short, fixed labels for SSH state. Never carry a server's failure text
//! into a pane search result, window title or accessibility announcement.
use w11term::{
    events::SshConnectionPhase,
    prompts::{Prompt, Question},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Phase {
    Queued,
    Connecting,
    Reconnecting,
    Connected,
    Disconnected,
    Stopped,
    Failed,
}

impl From<SshConnectionPhase> for Phase {
    fn from(phase: SshConnectionPhase) -> Self {
        match phase {
            SshConnectionPhase::Queued => Self::Queued,
            SshConnectionPhase::Connecting => Self::Connecting,
            SshConnectionPhase::Reconnecting { .. } => Self::Reconnecting,
            SshConnectionPhase::Connected => Self::Connected,
            SshConnectionPhase::Disconnected => Self::Disconnected,
            SshConnectionPhase::Stopped => Self::Stopped,
            SshConnectionPhase::Failed(_) => Self::Failed,
        }
    }
}

impl Phase {
    pub(super) fn pending(self) -> bool {
        matches!(self, Self::Queued | Self::Connecting | Self::Reconnecting)
    }

    pub(super) fn offline(self) -> bool {
        matches!(self, Self::Disconnected | Self::Stopped | Self::Failed)
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Queued => "SSH queued",
            Self::Connecting => "SSH connecting",
            Self::Reconnecting => "SSH reconnecting",
            Self::Connected => "SSH connected",
            Self::Disconnected => "SSH disconnected",
            Self::Stopped => "SSH stopped",
            Self::Failed => "SSH failed",
        }
    }
}

// A prompt is independent of the transport phase. A retry can require
// authentication too. Only retain a fixed public label for the question.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Status {
    pub(super) phase: Phase,
    prompt: Option<&'static str>,
}

impl Status {
    pub(super) fn new(phase: SshConnectionPhase, prompt: Option<&Prompt>) -> Self {
        Self {
            phase: phase.into(),
            prompt: prompt.map(|p| match &p.question {
                Question::HostKey { .. } => "SSH host key required",
                Question::Authentication { .. } => "SSH sign-in required",
                Question::IdentityPassphrase { .. } => "SSH key passphrase required",
            }),
        }
    }

    pub(super) fn label(self) -> &'static str {
        self.prompt.unwrap_or_else(|| self.phase.label())
    }
}

#[derive(Clone, Copy)]
pub(super) enum Filter {
    All,
    Prompt,
    Pending,
    Offline,
    Exact(Phase),
}

impl Filter {
    pub(super) fn parse(word: &str) -> Option<Self> {
        use Phase::*;
        [
            ("ssh:all", Self::All),
            ("ssh:prompt", Self::Prompt),
            ("ssh:pending", Self::Pending),
            ("ssh:offline", Self::Offline),
            ("ssh:queued", Self::Exact(Queued)),
            ("ssh:connecting", Self::Exact(Connecting)),
            ("ssh:reconnecting", Self::Exact(Reconnecting)),
            ("ssh:connected", Self::Exact(Connected)),
            ("ssh:disconnected", Self::Exact(Disconnected)),
            ("ssh:stopped", Self::Exact(Stopped)),
            ("ssh:failed", Self::Exact(Failed)),
        ]
        .into_iter()
        .find(|(term, _)| word.eq_ignore_ascii_case(term))
        .map(|(_, filter)| filter)
    }

    pub(super) fn matches(self, status: Status) -> bool {
        match self {
            Self::All => true,
            Self::Prompt => status.prompt.is_some(),
            Self::Pending => status.phase.pending(),
            Self::Offline => status.phase.offline(),
            Self::Exact(expected) => expected == status.phase,
        }
    }
}
