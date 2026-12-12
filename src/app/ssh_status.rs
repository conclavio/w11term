//! Short, fixed labels for SSH state. Never carry a server's failure text
//! into a pane search result, window title or accessibility announcement.
use w11term::events::SshConnectionPhase;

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

#[derive(Clone, Copy)]
pub(super) enum Filter {
    All,
    Pending,
    Offline,
    Exact(Phase),
}

impl Filter {
    pub(super) fn parse(word: &str) -> Option<Self> {
        use Phase::*;
        [
            ("ssh:all", Self::All),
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

    pub(super) fn matches(self, phase: Phase) -> bool {
        use Phase::*;
        match self {
            Self::All => true,
            Self::Pending => matches!(phase, Queued | Connecting | Reconnecting),
            Self::Offline => matches!(phase, Disconnected | Stopped | Failed),
            Self::Exact(expected) => expected == phase,
        }
    }
}
