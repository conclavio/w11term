use super::{
    CommandLink, Event, GroupTranscriptLine, PendingSshAttempt, SavedDownload, SshAttemptOutcome,
};
use serde::Deserialize;
use std::{
    collections::VecDeque,
    fmt,
    sync::{Arc, Mutex, MutexGuard},
    time::Instant,
};

use tokio::sync::Notify;

const CAPACITY: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeTarget {
    Pane {
        pane: u64,
        sequence: u64,
    },
    SftpTransfer {
        pane: u64,
        sequence: u64,
    },
    GroupRun {
        tab: u64,
        submission: u64,
    },
    GroupCanary {
        tab: u64,
        submission: u64,
    },
    GroupOutput {
        tab: u64,
        submission: u64,
        pane: u64,
        line_id: u64,
    },
    GroupOutputMissing {
        tab: u64,
        submission: u64,
    },
    GroupLogins {
        tab: u64,
        sequence: u64,
    },
    GroupHealthWatch {
        tab: u64,
        watch: u64,
    },
}

/// The owner of an alert. A group output match can mention a pane but
/// belongs to the group, even if that pane moves or closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NoticeSource {
    Pane(u64),
    Group(u64),
}

impl NoticeTarget {
    pub fn source(self) -> NoticeSource {
        match self {
            Self::Pane { pane, .. } | Self::SftpTransfer { pane, .. } => NoticeSource::Pane(pane),
            Self::GroupRun { tab, .. }
            | Self::GroupCanary { tab, .. }
            | Self::GroupOutput { tab, .. }
            | Self::GroupOutputMissing { tab, .. }
            | Self::GroupLogins { tab, .. }
            | Self::GroupHealthWatch { tab, .. } => NoticeSource::Group(tab),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SshLoginResult {
    pub pane: u64,
    pub attempt: PendingSshAttempt,
    pub host: String,
    pub outcome: SshAttemptOutcome,
}

/// Filter by the source event, independently of its display text or language.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoticeCategory {
    Bell,
    Notification,
    Command,
    Ssh,
    Sftp,
    Output,
    Program,
    Recording,
    #[default]
    Group,
}

#[derive(Clone, Debug)]
pub struct Notice {
    arrival: u64,
    bell_count: u64,
    /// Original client event time. Ordering and identity use arrival IDs
    /// independently of clock changes and equal timestamps.
    pub received_at: chrono::DateTime<chrono::Utc>,
    pub category: NoticeCategory,
    effect: Effect,
    eviction: Option<Arc<Notify>>,
    pub target: NoticeTarget,
    pub source: Arc<str>,
    pub message: String,
    pub unread: bool,
    pub command: Option<CommandLink>,
    /// Only command notices have an exit status. It can outlive the history link.
    pub exit_code: Option<i32>,
    pub matched_line: Option<(u64, crate::search::MatchLocation)>,
    pub login_results: Option<Arc<[SshLoginResult]>>,
    pub saved_download: Option<SavedDownload>,
}

impl Notice {
    /// Unique to this arrival, even when a later alert reuses its target.
    pub fn arrival_id(&self) -> u64 {
        self.arrival
    }
}

#[derive(Default)]
struct NoticeDetails {
    previous_bell: Option<u64>,
    category: NoticeCategory,
    received_at: Option<chrono::DateTime<chrono::Utc>>,
    matched_line: Option<(u64, crate::search::MatchLocation)>,
    command: Option<CommandLink>,
    exit_code: Option<i32>,
    login_results: Option<Arc<[SshLoginResult]>>,
    saved_download: Option<SavedDownload>,
}

#[derive(Clone, Copy, Debug, Default)]
enum Effect {
    #[default]
    None,
    FlashTaskbar,
    VisualBell(Instant),
}

#[derive(Default)]
pub struct InboxWake {
    pub watches_changed: bool,
    pub activity_changed: bool,
    pub flash_taskbar: bool,
    pub bells: Vec<(u64, Instant)>,
}

#[derive(Default)]
struct State {
    rows: VecDeque<Notice>,
    wake_pending: bool,
    watches_changed: bool,
    activity_changed: bool,
}

/// Window-wide, independently acknowledged view of the pane event journals.
#[derive(Clone)]
pub struct Inbox {
    state: Arc<Mutex<State>>,
    changes: tokio::sync::watch::Sender<()>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl fmt::Debug for Inbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Inbox").finish_non_exhaustive()
    }
}

pub(crate) fn display_field(field: &str) -> String {
    display_field_with_limit(field, 200)
}

pub(super) fn sftp_transfer_text(field: &str) -> String {
    display_field_with_limit(field, 640)
}

fn display_field_with_limit(field: &str, limit: usize) -> String {
    let prefix: String = field.chars().take(limit).collect();
    prefix
        .split(|c: char| {
            c.is_whitespace()
                || c.is_control()
                || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn notification_text(data: &serde_json::Value) -> String {
    let message = ["title", "body"]
        .into_iter()
        .filter_map(|field| data[field].as_str())
        .map(display_field)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    if message.is_empty() {
        return "Notification".into();
    }
    message.chars().take(200).collect()
}

impl Inbox {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            state: Default::default(),
            changes: tokio::sync::watch::channel(()).0,
            wake: Arc::new(wake),
        }
    }

    /// Independent of the coalesced UI wake. A control client can wait for
    /// rows even while the window is minimized or a prior wake is pending.
    pub(crate) fn subscribe(&self) -> tokio::sync::watch::Receiver<()> {
        self.changes.subscribe()
    }

    pub(crate) fn notify_change(&self) {
        let _ = self.changes.send(());
    }

    pub(super) fn receive(&self, pane: u64, source: &Arc<str>, event: &Event, live: bool) {
        let mut exit_code = None;
        let (category, message) = match event.kind.as_str() {
            "bell" => (NoticeCategory::Bell, "Bell".to_owned()),
            "ssh-health-spike" => {
                let Ok(spike) = super::HealthSpike::deserialize(&event.data) else {
                    return;
                };
                (
                    NoticeCategory::Ssh,
                    format!("SSH Health paused · {}", spike.description()),
                )
            }
            "ssh-log-match" => {
                let Some(line) = event.data["line"].as_u64().filter(|&n| n != 0) else {
                    return;
                };
                let reader = match event.data["source"].as_str() {
                    Some("health") => "SSH Health",
                    Some("sftp") => "SFTP",
                    _ => return,
                };
                (
                    NoticeCategory::Ssh,
                    format!("{reader} log paused · Match on line {line}"),
                )
            }
            "ssh-docker-activity-match" => (
                NoticeCategory::Ssh,
                "SSH Health paused · Matching Docker event".to_owned(),
            ),
            "ssh-descriptor-limit" => {
                let (Some(pid), Some(count), Some(limit)) = (
                    event.data["pid"].as_u64().filter(|&n| n != 0),
                    event.data["count"].as_u64().filter(|&n| n != 0),
                    event.data["soft_limit"].as_u64().filter(|&n| n != 0),
                ) else {
                    return;
                };
                (
                    NoticeCategory::Ssh,
                    format!(
                        "Descriptor watch paused · PID {pid} · {count} open · Soft limit {limit}"
                    ),
                )
            }
            "ssh-process-match" => {
                let Some(count) = event.data["count"].as_u64().filter(|&n| n != 0) else {
                    return;
                };
                let noun = if count == 1 { "process" } else { "processes" };
                (
                    NoticeCategory::Ssh,
                    format!("SSH Health paused · {count} matching {noun}"),
                )
            }
            "ssh-connection" => (
                NoticeCategory::Ssh,
                match event.data["alert"].as_str() {
                    Some("disconnected") => "SSH disconnected",
                    Some("restored") => "SSH connection restored",
                    _ => return,
                }
                .to_owned(),
            ),
            "pane-output" => (NoticeCategory::Output, "New terminal output".to_owned()),
            "pane-program" => (
                NoticeCategory::Program,
                match event.data["status"].as_str().unwrap_or_default() {
                    "needs-approval" => "Program needs approval",
                    "needs-answer" => "Program needs an answer",
                    "needs-sign-in" => "Program needs sign-in",
                    "waiting" => "Program needs input",
                    "done" => "Program finished",
                    "error" => "Program reported an error",
                    _ => return,
                }
                .to_owned(),
            ),
            "pane-match" => (NoticeCategory::Output, "Matching terminal line".to_owned()),
            "pane-quiet" => {
                let Some(seconds) = event.data["seconds"].as_u64() else {
                    return;
                };
                (
                    NoticeCategory::Output,
                    format!("No terminal output for {seconds} seconds"),
                )
            }
            "recording-error" => {
                let Some(error) = event.data["error"].as_str() else {
                    return;
                };
                let reason = display_field(error);
                (
                    NoticeCategory::Recording,
                    if reason.is_empty() {
                        "Recording failed".into()
                    } else {
                        format!("Recording failed · {reason}")
                            .chars()
                            .take(200)
                            .collect()
                    },
                )
            }
            "sftp-transfer" if event.data["background"] == true => {
                let Some(message) = event.data["message"].as_str() else {
                    return;
                };
                (
                    NoticeCategory::Sftp,
                    format!("SFTP transfer · {}", sftp_transfer_text(message)),
                )
            }
            "command-finished" => {
                exit_code = event.data["exit_code"]
                    .as_i64()
                    .and_then(|code| i32::try_from(code).ok());
                (
                    NoticeCategory::Command,
                    exit_code.map_or_else(
                        || "Command finished · exit status unavailable".into(),
                        |code| format!("Command finished · exit code {code}"),
                    ),
                )
            }
            "notification" => (
                NoticeCategory::Notification,
                event.data["summary"]
                    .as_str()
                    .map_or_else(|| notification_text(&event.data), str::to_owned),
            ),
            _ => return,
        };
        let target = if event.kind == "sftp-transfer" {
            NoticeTarget::SftpTransfer {
                pane,
                sequence: event.sequence,
            }
        } else {
            NoticeTarget::Pane {
                pane,
                sequence: event.sequence,
            }
        };
        self.push(
            target,
            source.clone(),
            message,
            NoticeDetails {
                category,
                received_at: i64::try_from(event.timestamp_ms)
                    .ok()
                    .and_then(chrono::DateTime::from_timestamp_millis),
                command: event.command,
                exit_code,
                previous_bell: event.previous_bell,
                matched_line: event.matched_line,
                saved_download: event.saved_download.clone(),
                ..NoticeDetails::default()
            },
            (
                match (live, event.kind.as_str()) {
                    (
                        true,
                        "command-finished"
                        | "pane-output"
                        | "pane-quiet"
                        | "pane-match"
                        | "pane-program"
                        | "ssh-descriptor-limit"
                        | "ssh-process-match"
                        | "ssh-health-spike"
                        | "ssh-log-match"
                        | "ssh-docker-activity-match",
                    ) => Effect::FlashTaskbar,
                    (true, "notification") if event.data["protocol"] == "kitty" => {
                        Effect::FlashTaskbar
                    }
                    (true, "ssh-connection") if event.data["alert"] == "disconnected" => {
                        Effect::FlashTaskbar
                    }
                    (true, "bell") => Effect::VisualBell(Instant::now()),
                    _ => Effect::None,
                },
                event.eviction.clone(),
            ),
        );
    }

    pub(super) fn group_finished(
        &self,
        tab: u64,
        submission: u64,
        source: &str,
        succeeded: usize,
        attention: usize,
        skipped: usize,
    ) {
        let attention_verb = if attention == 1 { "needs" } else { "need" };
        let mut message = format!(
            "Group run finished · {succeeded} succeeded · {attention} {attention_verb} attention"
        );
        if skipped > 0 {
            message.push_str(&format!(" · {skipped} skipped"));
        }
        self.push(
            NoticeTarget::GroupRun { tab, submission },
            display_field(source).into(),
            message,
            NoticeDetails::default(),
            (Effect::FlashTaskbar, None),
        );
    }

    pub fn group_canary_finished(
        &self,
        tab: u64,
        submission: u64,
        source: &str,
        host: &str,
        succeeded: bool,
    ) {
        let result = if succeeded {
            "Canary ready for approval"
        } else {
            "Canary did not report a successful exit"
        };
        self.push(
            NoticeTarget::GroupCanary { tab, submission },
            display_field(source).into(),
            format!("{result} · {}", display_field(host)),
            NoticeDetails::default(),
            (Effect::FlashTaskbar, None),
        );
    }

    pub fn group_connections_finished(
        &self,
        tab: u64,
        sequence: u64,
        source: &str,
        results: Vec<SshLoginResult>,
    ) {
        let (mut connected, mut failed, mut stopped, mut closed) = (0, 0, 0, 0);
        for result in &results {
            match result.outcome {
                SshAttemptOutcome::Connected => connected += 1,
                SshAttemptOutcome::Failed(_) => failed += 1,
                SshAttemptOutcome::Stopped => stopped += 1,
                SshAttemptOutcome::Closed => closed += 1,
            }
        }
        self.push(
            NoticeTarget::GroupLogins { tab, sequence },
            display_field(source).into(),
            format!("SSH logins finished · {connected} connected · {failed} failed · {stopped} stopped · {closed} closed"),
            NoticeDetails {
                login_results: Some(results.into()),
                ..NoticeDetails::default()
            },
            (Effect::FlashTaskbar, None),
        );
    }

    pub fn group_health_watch_needs_attention(
        &self,
        tab: u64,
        watch: u64,
        source: &str,
        message: &str,
    ) {
        self.push(
            NoticeTarget::GroupHealthWatch { tab, watch },
            display_field(source).into(),
            display_field(message),
            NoticeDetails::default(),
            (Effect::FlashTaskbar, None),
        );
    }

    pub(super) fn group_output_matched(
        &self,
        tab: u64,
        submission: u64,
        source: &str,
        host: &str,
        line: &GroupTranscriptLine,
    ) {
        let host = display_field(host);
        let excerpt = display_field(&line.text);
        let mut message = format!("Matched output · {host}");
        if !excerpt.is_empty() {
            message.push_str(&format!(" · {excerpt}"));
        }
        self.push(
            NoticeTarget::GroupOutput {
                tab,
                submission,
                pane: line.pane,
                line_id: line.id,
            },
            display_field(source).into(),
            message,
            NoticeDetails::default(),
            (Effect::FlashTaskbar, None),
        );
    }

    pub(super) fn group_output_unmatched(
        &self,
        tab: u64,
        submission: u64,
        source: &str,
        query: &str,
        confirmed: bool,
    ) {
        let status = if confirmed {
            "Expected output missing"
        } else {
            "Could not verify expected output"
        };
        self.push_output_expectation(tab, submission, source, query, status);
    }

    pub(super) fn group_output_missing_by_host(
        &self,
        tab: u64,
        submission: u64,
        source: &str,
        query: &str,
        missing: usize,
        unverified: usize,
    ) {
        let count_hosts = |count| format!("{count} {}", if count == 1 { "host" } else { "hosts" });
        let mut parts = Vec::new();
        if missing > 0 {
            parts.push(format!(
                "Expected output missing on {}",
                count_hosts(missing)
            ));
        }
        if unverified > 0 {
            parts.push(format!(
                "Could not verify expected output on {}",
                count_hosts(unverified)
            ));
        }
        self.push_output_expectation(tab, submission, source, query, &parts.join(" · "));
    }

    fn push_output_expectation(
        &self,
        tab: u64,
        submission: u64,
        source: &str,
        query: &str,
        status: &str,
    ) {
        let query = display_field(query);
        let message = if query.is_empty() {
            status.into()
        } else {
            format!("{status} · {query}")
        };
        self.push(
            NoticeTarget::GroupOutputMissing { tab, submission },
            display_field(source).into(),
            message,
            NoticeDetails::default(),
            (Effect::FlashTaskbar, None),
        );
    }

    fn push(
        &self,
        target: NoticeTarget,
        source: Arc<str>,
        mut message: String,
        details: NoticeDetails,
        (effect, eviction): (Effect, Option<Arc<Notify>>),
    ) {
        let mut state = self.state.lock().unwrap();
        let mut bell_count = 1;
        if let (Some(sequence), NoticeTarget::Pane { pane, .. }) = (details.previous_bell, target) {
            // Use the exact predecessor, even with other alerts interleaved.
            // Give the new row a fresh arrival so stale actions cannot read it.
            let previous = NoticeTarget::Pane { pane, sequence };
            if let Some(i) = state
                .rows
                .iter()
                .rposition(|row| row.unread && row.target == previous)
                && let Some(row) = state.rows.remove(i)
            {
                bell_count = row.bell_count.saturating_add(1);
                message = format!("Bell ×{bell_count}");
                // Keep the newest live pulse. The renderer throttles outlines
                // independently, and an earlier bell may have been invisible.
            }
        }
        if state.rows.len() == CAPACITY
            && let Some(eviction) = state.rows.pop_front().and_then(|notice| notice.eviction)
        {
            eviction.notify_one();
        }
        state.rows.push_back(Notice {
            category: details.category,
            bell_count,
            received_at: details.received_at.unwrap_or_else(chrono::Utc::now),
            arrival: {
                static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            },
            target,
            effect,
            eviction,
            source,
            message,
            unread: true,
            command: details.command,
            exit_code: details.exit_code,
            matched_line: details.matched_line,
            login_results: details.login_results,
            saved_download: details.saved_download,
        });
        self.notify_change();
        self.wake_ui(state);
    }

    pub(crate) fn command_links_changed(
        &self,
        pane: u64,
        changed: impl Fn(CommandLink) -> bool,
    ) -> bool {
        self.state.lock().unwrap().rows.iter().any(|row| {
            matches!(row.target, NoticeTarget::Pane { pane: from, .. } if from == pane)
                && row.command.is_some_and(&changed)
        })
    }

    pub(crate) fn refresh(&self) {
        self.wake_ui(self.state.lock().unwrap());
    }

    pub(super) fn watches_changed(&self) {
        let mut state = self.state.lock().unwrap();
        state.watches_changed = true;
        self.wake_ui(state);
    }

    pub(super) fn activity_changed(&self, watch_fired: bool) {
        let mut state = self.state.lock().unwrap();
        state.activity_changed = true;
        state.watches_changed |= watch_fired;
        self.wake_ui(state);
    }

    fn wake_ui(&self, mut state: MutexGuard<'_, State>) {
        if !state.wake_pending {
            state.wake_pending = true;
            drop(state);
            (self.wake)();
        }
    }

    /// Consume transient UI effects once, keeping the notices for the inbox.
    pub fn acknowledge_wake(&self) -> InboxWake {
        let mut state = self.state.lock().unwrap();
        let mut wake = InboxWake::default();
        if !std::mem::take(&mut state.wake_pending) {
            return wake;
        }
        wake.watches_changed = std::mem::take(&mut state.watches_changed);
        wake.activity_changed = std::mem::take(&mut state.activity_changed);
        for item in &mut state.rows {
            match (std::mem::take(&mut item.effect), item.target) {
                (Effect::FlashTaskbar, _) => wake.flash_taskbar |= item.unread,
                (Effect::VisualBell(at), NoticeTarget::Pane { pane, .. }) => {
                    wake.bells.push((pane, at));
                }
                _ => {}
            }
        }
        wake
    }

    pub(super) fn same_window(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }

    pub(super) fn move_pane_to(&self, pane: u64, target: &Self) {
        let mut moved = Vec::new();
        self.state.lock().unwrap().rows.retain(|notice| {
            if notice.target.source() == NoticeSource::Pane(pane) {
                let mut notice = notice.clone();
                if matches!(notice.effect, Effect::VisualBell(_)) {
                    notice.effect = Effect::None;
                }
                moved.push(notice);
                false
            } else {
                true
            }
        });
        if moved.is_empty() {
            return;
        }
        let mut dest = target.state.lock().unwrap();
        dest.rows.extend(moved);
        dest.wake_pending = true;
        dest.rows
            .make_contiguous()
            .sort_by_key(|notice| notice.arrival);
        let excess = dest.rows.len().saturating_sub(CAPACITY);
        for eviction in dest
            .rows
            .drain(..excess)
            .filter_map(|notice| notice.eviction)
        {
            eviction.notify_one();
        }
        drop(dest);
        self.notify_change();
        target.notify_change();
        (self.wake)();
        (target.wake)();
    }

    pub fn unread_count(&self) -> usize {
        self.state
            .lock()
            .unwrap()
            .rows
            .iter()
            .filter(|row| row.unread)
            .count()
    }

    pub fn rows(&self) -> Vec<Notice> {
        self.state
            .lock()
            .unwrap()
            .rows
            .iter()
            .rev()
            .cloned()
            .collect()
    }

    pub fn unread_targets(&self) -> Vec<NoticeTarget> {
        self.state
            .lock()
            .unwrap()
            .rows
            .iter()
            .filter(|row| row.unread)
            .map(|row| row.target)
            .collect()
    }

    /// Capture only identifiers for a pending acknowledgement. The predicate
    /// runs while locked and newer notices must stay unread.
    pub fn unread_arrivals_matching(
        &self,
        mut includes: impl FnMut(NoticeTarget) -> bool,
    ) -> std::collections::BTreeSet<u64> {
        self.state
            .lock()
            .unwrap()
            .rows
            .iter()
            .filter(|row| row.unread && includes(row.target))
            .map(Notice::arrival_id)
            .collect()
    }

    pub fn command_link(&self, pane: u64, sequence: u64) -> Option<CommandLink> {
        self.state
            .lock()
            .unwrap()
            .rows
            .iter()
            .find(|row| row.target == NoticeTarget::Pane { pane, sequence })?
            .command
    }

    pub fn group_login_notice(&self, target: NoticeTarget) -> Option<Notice> {
        self.state
            .lock()
            .unwrap()
            .rows
            .iter()
            .find(|row| row.target == target && row.login_results.is_some())
            .cloned()
    }

    pub(super) fn has_notification(&self, pane: u64, sequence: u64) -> bool {
        let target = NoticeTarget::Pane { pane, sequence };
        self.state
            .lock()
            .unwrap()
            .rows
            .iter()
            .any(|row| row.target == target)
    }

    pub(super) fn remove_notification(&self, pane: u64, sequence: u64) {
        let target = NoticeTarget::Pane { pane, sequence };
        let mut state = self.state.lock().unwrap();
        if let Some(index) = state.rows.iter().position(|row| row.target == target) {
            state.rows.remove(index);
            self.notify_change();
            self.wake_ui(state);
        }
    }

    pub fn mark_read(&self, pane: u64, sequence: u64) -> bool {
        self.mark_target_read(NoticeTarget::Pane { pane, sequence })
    }

    pub fn read_pane_notice(&self, pane: u64, sequence: u64) -> Option<Notice> {
        let mut state = self.state.lock().unwrap();
        let row = state
            .rows
            .iter_mut()
            .find(|row| row.target == NoticeTarget::Pane { pane, sequence })?;
        row.unread = false;
        self.notify_change();
        Some(row.clone())
    }

    pub fn read_group_output_notice(&self, target: NoticeTarget) -> Option<String> {
        let NoticeTarget::GroupOutput { .. } = target else {
            return None;
        };
        let mut state = self.state.lock().unwrap();
        let row = state.rows.iter_mut().find(|row| row.target == target)?;
        row.unread = false;
        self.notify_change();
        Some(row.message.clone())
    }

    /// Resolve the original command only while this exact alert is retained.
    pub fn arrival_command(&self, arrival: u64, target: NoticeTarget) -> Option<CommandLink> {
        self.state
            .lock()
            .unwrap()
            .rows
            .iter()
            .find(|row| {
                row.arrival == arrival
                    && row.target == target
                    && row.category == NoticeCategory::Command
            })?
            .command
    }

    /// Return just the retained summary, even if another row now has the same target.
    pub fn arrival_message(&self, arrival: u64, target: NoticeTarget) -> Option<String> {
        self.state
            .lock()
            .unwrap()
            .rows
            .iter()
            .find(|row| row.arrival == arrival && row.target == target)
            .map(|row| row.message.clone())
    }

    /// Set one inbox row's state from the UI without firing its actions or
    /// replaying any transient effects. Returns false if the row has retired.
    pub fn set_arrival_unread(&self, arrival: u64, target: NoticeTarget, unread: bool) -> bool {
        self.change_arrival_unread(arrival, target, |_| unread)
    }

    pub fn toggle_arrival_unread(&self, arrival: u64, target: NoticeTarget) -> bool {
        self.change_arrival_unread(arrival, target, |unread| !unread)
    }

    fn change_arrival_unread(
        &self,
        arrival: u64,
        target: NoticeTarget,
        change: impl FnOnce(bool) -> bool,
    ) -> bool {
        let mut state = self.state.lock().unwrap();
        let Some(row) = state
            .rows
            .iter_mut()
            .find(|row| row.arrival == arrival && row.target == target)
        else {
            return false;
        };
        row.unread = change(row.unread);
        self.notify_change();
        true
    }

    pub fn mark_target_read(&self, target: NoticeTarget) -> bool {
        let mut state = self.state.lock().unwrap();
        if let Some(row) = state.rows.iter_mut().find(|row| row.target == target) {
            row.unread = false;
            self.notify_change();
            return true;
        }
        false
    }

    pub fn read_saved_download(&self, target: NoticeTarget) -> Option<SavedDownload> {
        let NoticeTarget::SftpTransfer { .. } = target else {
            return None;
        };
        let mut state = self.state.lock().unwrap();
        let row = state.rows.iter_mut().find(|row| row.target == target)?;
        let location = row.saved_download.clone()?;
        row.unread = false;
        self.notify_change();
        Some(location)
    }

    pub fn mark_all_read(&self) {
        self.mark_read_matching(|_| true);
    }

    /// Validate and acknowledge an external snapshot in one lock. A moved,
    /// replaced or evicted notice invalidates the whole acknowledgement.
    pub(crate) fn mark_arrivals_read(&self, ids: &[u64]) -> anyhow::Result<usize> {
        anyhow::ensure!(
            (1..=CAPACITY).contains(&ids.len()),
            "provide 1 to {CAPACITY} alert IDs"
        );
        let wanted: std::collections::BTreeSet<_> = ids.iter().copied().collect();
        anyhow::ensure!(wanted.len() == ids.len(), "provide each alert ID once");
        let mut state = self.state.lock().unwrap();
        let matches: Vec<_> = state
            .rows
            .iter_mut()
            .filter(|row| wanted.contains(&row.arrival_id()))
            .collect();
        anyhow::ensure!(
            matches.len() == wanted.len(),
            "an alert is no longer in this window. Run list-alerts again"
        );
        let mut marked = 0;
        for row in matches {
            if std::mem::take(&mut row.unread) {
                marked += 1;
            }
        }
        if marked > 0 {
            self.notify_change();
            self.wake_ui(state);
        }
        Ok(marked)
    }

    /// The predicate runs while the inbox is locked.
    pub fn mark_read_matching(&self, mut includes: impl FnMut(NoticeTarget) -> bool) {
        self.mark_notices_read(|row| includes(row.target));
    }

    /// The predicate runs while the inbox is locked.
    pub fn mark_notices_read(&self, mut includes: impl FnMut(&Notice) -> bool) {
        let mut changed = false;
        for row in &mut self.state.lock().unwrap().rows {
            if row.unread && includes(row) {
                row.unread = false;
                changed = true;
            }
        }
        if changed {
            self.notify_change();
        }
    }

    pub fn clear(&self) {
        let mut state = self.state.lock().unwrap();
        for eviction in state.rows.drain(..).filter_map(|notice| notice.eviction) {
            eviction.notify_one();
        }
        self.notify_change();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copying_and_toggling_follow_an_arrival_through_reused_targets() {
        let inbox = Inbox::new(|| {});
        inbox.group_health_watch_needs_attention(9, 7, "Fleet", "First");
        let first = inbox.rows().pop().unwrap();
        let id = first.arrival_id();
        inbox.group_health_watch_needs_attention(9, 7, "Fleet", "Second");
        assert_eq!(
            inbox.arrival_message(id, first.target).as_ref(),
            Some(&first.message)
        );
        assert_eq!(inbox.unread_count(), 2);
        assert!(inbox.toggle_arrival_unread(id, first.target));
        assert!(inbox.rows()[0].unread && !inbox.rows()[1].unread);
        assert!(inbox.toggle_arrival_unread(id, first.target));
        assert_eq!(inbox.unread_count(), 2);
        inbox.clear();
        inbox.group_health_watch_needs_attention(9, 7, "Fleet", "Third");
        assert_eq!(inbox.arrival_message(id, first.target), None);
        assert!(!inbox.toggle_arrival_unread(id, first.target));
        assert_eq!(inbox.unread_count(), 1);
    }

    #[test]
    fn one_alert_can_be_flagged_again_without_replaying_its_actions() {
        let inbox = Inbox::new(|| {});
        inbox.group_health_watch_needs_attention(9, 7, "Fleet", "First");
        inbox.group_health_watch_needs_attention(9, 7, "Fleet", "Second");
        assert!(inbox.acknowledge_wake().flash_taskbar);
        let first = inbox.rows()[1].clone();
        let id = first.arrival_id();
        assert!(!inbox.set_arrival_unread(
            id,
            NoticeTarget::GroupHealthWatch { tab: 9, watch: 8 },
            false
        ));
        assert_eq!(inbox.unread_count(), 2);
        assert!(inbox.set_arrival_unread(id, first.target, false));
        assert!(inbox.rows()[0].unread && !inbox.rows()[1].unread);
        assert!(inbox.set_arrival_unread(id, first.target, true));
        assert_eq!(inbox.unread_count(), 2);
        assert!(!inbox.acknowledge_wake().flash_taskbar);
        inbox.clear();
        inbox.group_health_watch_needs_attention(9, 7, "Fleet", "Third");
        assert!(!inbox.set_arrival_unread(id, first.target, false));
        assert_eq!(inbox.unread_count(), 1);
    }

    #[test]
    fn acknowledging_a_snapshot_preserves_newer_alerts_and_wakes_the_ui_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let wakes = Arc::new(AtomicUsize::new(0));
        let sink = wakes.clone();
        let inbox = Inbox::new(move || {
            sink.fetch_add(1, Ordering::Relaxed);
        });
        inbox.group_health_watch_needs_attention(4, 2, "Fleet", "East");
        inbox.group_health_watch_needs_attention(4, 2, "Fleet", "West");
        let ids: Vec<_> = inbox.rows().iter().map(Notice::arrival_id).collect();
        inbox.group_health_watch_needs_attention(4, 2, "Fleet", "Next");
        inbox.acknowledge_wake();
        assert!(inbox.mark_arrivals_read(&[]).is_err());
        assert!(inbox.mark_arrivals_read(&[ids[0], ids[0]]).is_err());
        assert!(inbox.mark_arrivals_read(&[ids[0], u64::MAX]).is_err());
        assert!(inbox.mark_arrivals_read(&[0; CAPACITY + 1]).is_err());
        assert_eq!(inbox.unread_count(), 3);
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        assert_eq!(inbox.mark_arrivals_read(&ids).unwrap(), 2);
        assert_eq!(inbox.unread_count(), 1);
        assert!(inbox.rows()[0].unread);
        assert!(!inbox.acknowledge_wake().flash_taskbar);
        assert_eq!(inbox.mark_arrivals_read(&ids).unwrap(), 0);
        assert_eq!(wakes.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn marking_filtered_alerts_skips_later_arrivals_for_the_same_target() {
        let inbox = Inbox::new(|| {});
        inbox.group_finished(4, 2, "Fleet", 2, 0, 0);
        inbox.group_health_watch_needs_attention(4, 2, "Fleet", "East");
        let displayed = inbox.rows()[0].arrival_id();
        inbox.group_health_watch_needs_attention(4, 2, "Fleet", "West");
        inbox.mark_notices_read(|row| row.arrival_id() == displayed);
        let rows = inbox.rows();
        assert_eq!(rows[0].target, rows[1].target);
        assert!(rows[0].unread && !rows[1].unread && rows[2].unread);
    }

    #[test]
    fn a_canary_and_full_completion_for_the_same_run_are_read_independently() {
        let inbox = Inbox::new(|| {});
        let canary = NoticeTarget::GroupCanary {
            tab: 4,
            submission: 2,
        };
        let run = NoticeTarget::GroupRun {
            tab: 4,
            submission: 2,
        };

        inbox.group_canary_finished(4, 2, "Fleet", "East", true);
        inbox.group_finished(4, 2, "Fleet", 2, 0, 0);

        assert_eq!(inbox.unread_count(), 2);
        assert!(inbox.mark_target_read(canary));
        let rows = inbox.rows();
        assert_eq!(rows[0].target, run);
        assert!(rows[0].unread);
        assert_eq!(rows[1].target, canary);
        assert_eq!(rows[1].message, "Canary ready for approval · East");
        assert!(!rows[1].unread);
        assert!(inbox.mark_target_read(run));
        assert_eq!(inbox.unread_count(), 0);
    }

    #[test]
    fn a_health_watch_wakes_the_inbox_and_has_its_own_read_state() {
        let inbox = Inbox::new(|| {});
        inbox.group_finished(4, 2, "Fleet", 2, 0, 0);
        inbox.acknowledge_wake();
        inbox.group_health_watch_needs_attention(
            4,
            2,
            "Fleet",
            "Health watch exceeded limits · Round 2\n· East",
        );

        let watch = NoticeTarget::GroupHealthWatch { tab: 4, watch: 2 };
        assert!(inbox.acknowledge_wake().flash_taskbar);
        assert!(!inbox.acknowledge_wake().flash_taskbar);
        assert!(inbox.mark_target_read(watch));
        let rows = inbox.rows();
        assert_eq!(rows[0].target, watch);
        assert_eq!(
            rows[0].message,
            "Health watch exceeded limits · Round 2 · East"
        );
        assert!(!rows[0].unread);
        assert!(rows[1].unread);
    }

    use crate::events::Events;
    use serde_json::{Value, json};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn only_new_unread_command_completions_flash_the_current_owner_once() {
        let source = Inbox::new(|| {});
        let target = Inbox::new(|| {});
        let journal = Events::default();
        source.refresh();
        assert!(source.rows().is_empty());
        assert!(!source.acknowledge_wake().flash_taskbar);
        journal.push("command-finished", json!({"exit_code": null}));
        journal.connect_inbox(7, "SSH", &source);
        assert_eq!(
            source.rows()[0].message,
            "Command finished · exit status unavailable"
        );
        assert!(!source.acknowledge_wake().flash_taskbar);

        journal.push("bell", Value::Null);
        journal.push("notification", json!({"body":"command-finished"}));
        assert!(!source.acknowledge_wake().flash_taskbar);
        journal.push(
            "command-finished",
            json!({"exit_code": 17, "body":"private"}),
        );
        journal.push("command-finished", json!({"exit_code": 17}));
        journal.connect_inbox(7, "SSH", &target);
        assert!(!source.acknowledge_wake().flash_taskbar);
        assert_eq!(target.rows()[0].message, "Command finished · exit code 17");
        assert!(target.acknowledge_wake().flash_taskbar);
        assert!(!target.acknowledge_wake().flash_taskbar);

        journal.connect_inbox(7, "SSH", &source);
        assert!(!source.acknowledge_wake().flash_taskbar);
        journal.push("command-finished", json!({"exit_code": 0}));
        source.mark_all_read();
        assert!(!source.acknowledge_wake().flash_taskbar);
    }

    #[test]
    fn event_time_survives_delayed_inbox_attachment_and_window_moves() {
        let source = Inbox::new(|| {});
        let dest = Inbox::new(|| {});
        let events = Events::default();
        events.push("bell", Value::Null);
        let stamp = 1_730_623_800_234;
        events.state.lock().unwrap().events[0].timestamp_ms = stamp;
        events.connect_inbox(1, "SSH", &source);
        let first = source.rows()[0].clone();
        assert_eq!(first.received_at.timestamp_millis(), stamp as i64);
        source.mark_all_read();
        events.connect_inbox(1, "SSH", &dest);
        let moved = dest.rows()[0].clone();
        assert_eq!(moved.received_at, first.received_at);
        assert_eq!(moved.arrival_id(), first.arrival_id());
        assert!(!moved.unread);
    }

    #[test]
    fn bell_bursts_share_one_unread_row_per_pane_and_reset_on_quiet_or_reconnect() {
        use std::time::Duration;
        let inbox = Inbox::new(|| {});
        let a = Events::default();
        let b = Events::default();
        a.connect_inbox(1, "ssh", &inbox);
        b.connect_inbox(2, "ssh", &inbox);
        let now = Instant::now();
        assert!(a.ring_bell(now));
        assert!(b.ring_bell(now));
        assert_eq!(inbox.acknowledge_wake().bells.len(), 2);
        for n in 1..19 {
            assert!(!a.ring_bell(now + Duration::from_millis(n * 300)));
        }
        assert_eq!(inbox.unread_count(), 2);
        assert_eq!(inbox.rows()[0].message, "Bell ×19");
        assert_eq!(inbox.rows()[1].message, "Bell");
        // The first pulse can arrive with visual bells disabled. A later
        // bell in the same audio burst still reaches the renderer once.
        let wake = inbox.acknowledge_wake();
        assert_eq!(wake.bells.len(), 1);
        assert_eq!(wake.bells[0].0, 1);
        assert!(inbox.acknowledge_wake().bells.is_empty());
        assert!(!inbox.mark_read(1, 1));
        assert!(inbox.mark_read(1, 19));
        let later = now + Duration::from_millis(5500);
        assert!(!a.ring_bell(later));
        assert_eq!(inbox.rows()[0].message, "Bell");
        assert!(!inbox.rows()[1].unread);
        inbox.clear();
        assert!(!a.ring_bell(later));
        assert_eq!(inbox.rows()[0].message, "Bell");
        let quiet = later + Duration::from_secs(2);
        assert!(a.ring_bell(quiet));
        a.terminal_connected(2, false);
        assert!(a.ring_bell(quiet));
        assert_eq!(inbox.unread_count(), 3);
    }

    #[test]
    fn moving_panes_keeps_inbox_order_and_read_state_and_routes_new_alerts() {
        let source = Inbox::new(|| {});
        let target = Inbox::new(|| {});
        let a = Events::default();
        let b = Events::default();
        a.connect_inbox(1, "ssh", &source);
        b.connect_inbox(2, "local", &source);
        a.push("bell", Value::Null);
        b.push("bell", Value::Null);
        a.push("bell", Value::Null);
        assert!(source.mark_read(1, 1));
        b.connect_inbox(2, "local", &target);
        a.connect_inbox(1, "ssh", &target);
        b.push("bell", Value::Null);
        assert!(source.rows().is_empty());
        assert_eq!(target.unread_count(), 3);
        let wake = target.acknowledge_wake();
        assert!(!wake.flash_taskbar);
        assert_eq!(
            wake.bells.len(),
            1,
            "only the new bell travels to the new window"
        );
        assert_eq!(wake.bells[0].0, 2);
        assert!(target.acknowledge_wake().bells.is_empty());
        let rows: Vec<_> = target.rows().into_iter().map(|n| n.target).collect();
        assert_eq!(
            rows,
            [(2, 2), (1, 2), (2, 1), (1, 1)]
                .map(|(pane, sequence)| NoticeTarget::Pane { pane, sequence })
        );
    }

    #[test]
    fn transfer_results_are_quiet_and_follow_the_owning_pane() {
        let events = Events::default();
        let first = Inbox::new(|| {});
        let second = Inbox::new(|| {});
        events.connect_inbox(12, "SSH", &first);
        let location = SavedDownload::BatchFolder(Arc::from(std::path::Path::new(r"C:\download")));
        let id = crate::sftp::TransferId {
            pane: 12,
            generation: 1,
            serial: 1,
        };
        events.sftp_transfer_finished(
            id,
            crate::sftp::TransferOutcome::Completed,
            "Downloaded\nreport \u{202e} 2 of 2 items completed.",
            Some(location.clone()),
            None,
            true,
        );
        let target = NoticeTarget::SftpTransfer {
            pane: 12,
            sequence: 1,
        };
        let row = &first.rows()[0];
        assert_eq!(row.target, target);
        assert_eq!(
            row.message,
            "SFTP transfer · Downloaded report 2 of 2 items completed."
        );
        assert!(row.unread);
        assert!(!first.mark_read(12, 1));
        let wake = first.acknowledge_wake();
        assert!(!wake.flash_taskbar && wake.bells.is_empty());

        events.connect_inbox(12, "SSH", &second);
        assert!(first.rows().is_empty());
        assert_eq!(second.unread_count(), 1);
        assert_eq!(second.read_saved_download(target), Some(location));
        assert_eq!(second.unread_count(), 0);
        let batch = events.since(0);
        assert_eq!(batch.events.len(), 1);
        assert_eq!(batch.events[0].kind, "sftp-transfer");
        assert_eq!(
            batch.events[0].data["message"],
            "Downloaded report 2 of 2 items completed."
        );
        let event = serde_json::to_value(&batch.events[0]).unwrap();
        assert!(event.get("saved_download").is_none());
        assert!(event["data"].get("local").is_none());
        assert_eq!(event["data"]["transfer_id"], "12:1:1");
        events.sftp_transfer_finished(
            crate::sftp::TransferId { serial: 2, ..id },
            crate::sftp::TransferOutcome::Completed,
            "Foreground result",
            None,
            None,
            false,
        );
        assert_eq!(second.rows().len(), 1);
        assert_eq!(events.since(1).events[0].data["background"], false);
    }

    #[test]
    fn window_aggregates_panes_and_replays_startup_once_without_consuming_the_journal() {
        let left = Events::default();
        let right = Events::default();
        let wakes = Arc::new(AtomicUsize::new(0));
        let signal = wakes.clone();
        let inbox = Inbox::new(move || {
            signal.fetch_add(1, Ordering::SeqCst);
        });
        left.push(
            "notification",
            json!({"title":"Task\nupdate","body":"  finished "}),
        );
        left.connect_inbox(1, "left", &inbox);
        left.connect_inbox(1, "left", &inbox);
        right.connect_inbox(2, "right", &inbox);
        right.push("bell", Value::Null);
        left.push("title", json!({"title":"other"}));
        assert_eq!(inbox.unread_count(), 2);
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        let rows = inbox.rows();
        assert_eq!(rows[0].message, "Bell");
        assert_eq!(&*rows[0].source, "right");
        assert_eq!(rows[1].message, "Task update · finished");
        assert!(inbox.mark_read(1, 1));
        assert!(inbox.rows()[0].unread);
        assert!(!inbox.rows()[1].unread);
        inbox.acknowledge_wake();
        right.push("bell", Value::Null);
        assert_eq!(wakes.load(Ordering::SeqCst), 2);
        inbox.mark_all_read();
        assert_eq!(inbox.unread_count(), 0);
        inbox.clear();
        assert!(inbox.rows().is_empty());
        assert_eq!(left.since(0).events.len(), 2);
    }

    #[test]
    fn evicted_and_cleared_notices_cannot_select_a_pane() {
        let events = Events::default();
        let inbox = Inbox::new(|| {});
        events.connect_inbox(7, "test", &inbox);
        for _ in 0..=CAPACITY {
            events.push("bell", Value::Null);
        }
        assert_eq!(inbox.rows().len(), CAPACITY);
        assert!(!inbox.mark_read(7, 1));
        assert!(inbox.mark_read(7, 2));
        inbox.clear();
        assert!(!inbox.mark_read(7, 2));
    }

    #[test]
    fn oversized_notice_keeps_a_bounded_single_line_summary_even_at_startup() {
        let events = Events::default();
        let inbox = Inbox::new(|| {});
        events.push(
            "notification",
            json!({"title":"Done\u{202e}\tbuilding","body":"é".repeat(5000)}),
        );
        events.connect_inbox(1, "dev", &inbox);
        let row = inbox.rows().pop().unwrap();
        assert!(row.message.starts_with("Done building · é"));
        assert_eq!(row.message.chars().count(), 200);
    }
}
