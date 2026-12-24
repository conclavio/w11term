//! Short, fixed labels for SSH state. Never carry a server's failure text
//! into a pane search result, window title or accessibility announcement.
use super::{AppTab, LiveTab, Source, TabId, Tabs, command_history};
use std::collections::{BTreeMap, BTreeSet};
use w11term::{
    events::{SshConnectionPhase, SshInterruption},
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Interruption {
    pub count: u64,
    pub started_unix_ms: u64,
    pub restored_after_ms: Option<u64>,
}

impl From<SshInterruption> for Interruption {
    fn from(gap: SshInterruption) -> Self {
        Self {
            count: gap.count,
            started_unix_ms: gap.started_unix_ms,
            // Only the completed duration is stable between activity updates.
            restored_after_ms: (!gap.in_progress()).then(|| gap.elapsed_ms()),
        }
    }
}

impl Interruption {
    pub(super) fn detail(self) -> String {
        let time = command_history::timestamp_label(self.started_unix_ms);
        let count = match self.count {
            1 => "1 disconnect".to_owned(),
            n => format!("{n} disconnects"),
        };
        let when = match (self.restored_after_ms, time) {
            (Some(ms), time) => {
                let duration = command_history::elapsed_label(ms);
                let since = time.map(|t| format!(" · Dropped {t}")).unwrap_or_default();
                format!("Recovered in {duration}{since}")
            }
            (None, Some(time)) => format!("Down since {time}"),
            (None, None) => "Still down".to_owned(),
        };
        format!("{when} · {count}")
    }
}

// A prompt is independent of the transport phase. A retry can require
// authentication too. Only retain a fixed public label for the question.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Status {
    pub(super) phase: Phase,
    pub(super) interruption: Option<Interruption>,
    prompt: Option<&'static str>,
}

impl Status {
    pub(super) fn new(phase: SshConnectionPhase, prompt: Option<&Prompt>) -> Self {
        Self {
            phase: phase.into(),
            interruption: None,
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
    Interruptions,
    Down,
    Restored,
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
            ("ssh:interruptions", Self::Interruptions),
            ("ssh:down", Self::Down),
            ("ssh:restored", Self::Restored),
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

    pub(super) fn shows_interruptions(self) -> bool {
        matches!(self, Self::Interruptions | Self::Down | Self::Restored)
    }

    pub(super) fn matches(self, status: Status) -> bool {
        match self {
            Self::All => true,
            Self::Prompt => status.prompt.is_some(),
            Self::Pending => status.phase.pending(),
            Self::Offline => status.phase.offline(),
            Self::Interruptions => status.interruption.is_some(),
            Self::Down => status
                .interruption
                .is_some_and(|gap| gap.restored_after_ms.is_none()),
            Self::Restored => status
                .interruption
                .is_some_and(|gap| gap.restored_after_ms.is_some()),
            Self::Exact(expected) => expected == status.phase,
        }
    }
}

// Build one snapshot per header refresh. The switcher can reuse it as the
// highlighted row changes, even if the tab sidebar is hidden or expanded.
#[derive(Default)]
pub(super) struct Summaries(BTreeMap<TabId, ConnectionSummary>);

impl Summaries {
    pub(super) fn record(&mut self, group: TabId, live: &LiveTab) -> Option<&'static str> {
        if !matches!(live.source, Source::Ssh(_)) {
            return None;
        }
        let phase = live.session.events.ssh_connection_phase()?;
        if phase == SshConnectionPhase::Connected {
            return None;
        }
        let status = Status::new(phase, live.session.frames.load().prompt.as_ref());
        self.0.entry(group).or_default().record(status);
        Some(status.label())
    }

    pub(super) fn labels(self, tabs: &Tabs<AppTab>) -> BTreeMap<TabId, String> {
        if self.0.is_empty() {
            return BTreeMap::new();
        }
        let splits = tabs.split_group_ids().collect::<BTreeSet<_>>();
        self.0
            .into_iter()
            .filter_map(|(group, summary)| Some((group, summary.label(splits.contains(&group))?)))
            .collect()
    }
}

pub(super) fn with_destination(connection: &str, target: Option<String>) -> String {
    match target {
        Some(target) => format!("{connection} · {target}"),
        None => connection.to_owned(),
    }
}

#[derive(Default)]
struct ConnectionSummary {
    single: Option<&'static str>,
    prompts: usize,
    pending: usize,
    offline: usize,
}

impl ConnectionSummary {
    fn record(&mut self, status: Status) {
        // A prompt is also a pending login. Count the pane only once and
        // put the action the user can take first in a narrow row.
        if Filter::Prompt.matches(status) {
            self.prompts += 1;
        } else if status.phase.pending() {
            self.pending += 1;
        } else if status.phase.offline() {
            self.offline += 1;
        } else {
            return;
        }
        self.single = Some(status.label());
    }

    fn label(&self, split: bool) -> Option<String> {
        let single = self.single?;
        if !split {
            return Some(single.to_owned());
        }
        let mut labels = Vec::new();
        if self.prompts > 0 {
            let noun = if self.prompts == 1 {
                "prompt"
            } else {
                "prompts"
            };
            labels.push(format!("{} SSH {noun}", self.prompts));
        }
        for (count, label) in [(self.offline, "offline"), (self.pending, "pending")] {
            if count > 0 {
                let prefix = if labels.is_empty() { "SSH " } else { "" };
                labels.push(format!("{count} {prefix}{label}"));
            }
        }
        Some(labels.join(" · "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tab_summary_names_single_ssh_failures_and_counts_hidden_split_problems() {
        use w11term::events::SshConnectionPhase::{self, *};
        let connection_summary = |phases: &[SshConnectionPhase], split| {
            let mut summary = ConnectionSummary::default();
            for phase in phases {
                summary.record(Status::new(phase.clone(), None));
            }
            summary.label(split)
        };
        let reconnecting = Reconnecting { attempt: None };
        let failed = Failed("untrusted".into());
        assert_eq!(connection_summary(&[], false), None);
        assert_eq!(connection_summary(&[Connected], false), None);
        assert_eq!(connection_summary(&[Connected, Connected], true), None);
        assert_eq!(
            connection_summary(std::slice::from_ref(&reconnecting), false).as_deref(),
            Some("SSH reconnecting")
        );
        assert_eq!(
            connection_summary(std::slice::from_ref(&failed), false).as_deref(),
            Some("SSH failed")
        );
        assert_eq!(
            connection_summary(&[Disconnected], true).as_deref(),
            Some("1 SSH offline")
        );
        assert_eq!(
            connection_summary(&[Queued, Connecting], true).as_deref(),
            Some("2 SSH pending")
        );
        assert_eq!(
            connection_summary(
                &[Disconnected, failed, Stopped, Connected, reconnecting],
                true
            )
            .as_deref(),
            Some("3 SSH offline · 1 pending")
        );
    }

    #[test]
    fn collapsed_prompts_take_priority_without_counting_the_same_login_twice() {
        use w11term::{
            events::SshConnectionPhase::*,
            prompts::{Prompt, Question},
        };
        let prompt = Prompt {
            id: 1,
            question: Question::IdentityPassphrase {
                identity: "private".into(),
                retry: false,
            },
        };
        let waiting = Status::new(Connecting, Some(&prompt));
        let mut summary = ConnectionSummary::default();
        summary.record(waiting);
        assert_eq!(
            summary.label(false).as_deref(),
            Some("SSH key passphrase required")
        );
        assert_eq!(summary.label(true).as_deref(), Some("1 SSH prompt"));
        summary.record(Status::new(Queued, None));
        summary.record(Status::new(Disconnected, None));
        summary.record(waiting);
        assert_eq!(
            summary.label(true).as_deref(),
            Some("2 SSH prompts · 1 offline · 1 pending")
        );
    }
}
