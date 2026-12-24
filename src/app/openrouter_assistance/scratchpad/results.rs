//! Local drafts for one scratchpad. Only selected, edited text enters a review.
use super::super::*;
use w11term::ssh::ReviewedCheck;
use w11term::ssh::health::ActivityCounters;
use wezterm_term::CompletedCommand;

pub(super) const MAX_CHECKS: usize = 12;
const COMMAND: &str = "Command · ";
pub(super) const SEPARATOR: &str = "\n\n";
const OMITTED: &str = "\n[Middle of this result omitted]\n";

#[derive(Default)]
pub(super) struct Results {
    pub(super) entries: Vec<Entry>,
}

pub(super) struct Entry {
    pub(super) ticket: Arc<()>,
    pub(super) label: String,
    // Display only. Evidence, command identity and activity remain independent.
    pub(super) local_name: String,
    pub(super) timing: String,
    pub(super) text: String,
    pub(super) included: bool,
    // Belongs to this local result even if another row is removed or added
    // while a separate, editable copy is attached to a follow-up.
    staged: Staged,
    // Local line numbers only. Attachment text is editable and cannot
    // establish whether a line was deliberately masked or deleted.
    shared_lines: std::collections::BTreeSet<usize>,
    status: String,
    pub(super) failed: bool,
    source: Origin,
    pub(super) truncated: bool,
    // The exact bytes in the rendered header that came from the approved
    // command. Never parse commands from output or keep a second cleartext copy.
    original: Option<std::ops::Range<usize>>,
    // Only the summary generated at collection time is eligible. Never
    // search SSH text for a heading that a remote command could imitate.
    summary_span: Option<std::ops::Range<usize>>,
    // Only the newest unedited Health entry can supply a future baseline.
    health_counters: Option<Box<ActivityCounters>>,
}

enum Origin {
    Check,
    Shell(u64, std::sync::Weak<CompletedCommand>),
    Report(usize, &'static str),
    Health,
}

// Comparison keys are deliberately separate from commands we can re-run.
#[derive(PartialEq, Eq)]
pub(super) enum CheckKey {
    Command(Arc<str>),
    Probe(&'static str),
    Health,
}

#[derive(Default, PartialEq, Eq)]
enum Staged {
    #[default]
    No,
    Yes,
    // Still referenced by the attachment, but the user has since changed
    // this checkbox for a future request.
    Reselected,
}

#[derive(Clone, Copy)]
pub enum Group {
    Finished,
    Failed,
    Latest,
    LatestPairs,
    ReportPairs,
    None,
}

#[derive(Clone, Copy)]
pub enum Scope {
    Selected,
    Unselected,
    All,
}

impl Scope {
    fn matches(self, entry: &Entry) -> bool {
        match self {
            Self::Selected => entry.included,
            Self::Unselected => !entry.included,
            Self::All => true,
        }
    }
}

impl Entry {
    fn finished(&self) -> bool {
        !self.partial() && !self.text.trim().is_empty()
    }

    pub(super) fn capture(
        entry: &Arc<CompletedCommand>,
        include_lines: bool,
        limit: usize,
    ) -> Result<Self, &'static str> {
        let prefix = if include_lines
            && let Some(line) = entry.command.as_deref().filter(|s| !s.trim().is_empty())
        {
            format!("Command line (quoted)\n{}\n", visible(line))
        } else {
            String::new()
        };
        let small = "This output could not fit. Raise the input limit or omit command lines.";
        let excerpt = command_history::analysis_excerpt_with_budget(
            entry,
            None,
            limit.checked_sub(prefix.len()).ok_or(small)?,
        )
        .ok_or(small)?;
        let status = command_history::command_status(entry);
        let truncated = excerpt.has_gap();
        let mut text = prefix;
        text.push_str(&excerpt.text);
        Ok(Self {
            ticket: Arc::new(()),
            label: format!("Shell output {} · {status}", entry.id),
            local_name: String::new(),
            timing: command_history::timing_label(entry),
            text: text.replace('\n', "\r"),
            included: true,
            staged: Staged::No,
            shared_lines: Default::default(),
            source: Origin::Shell(entry.id, Arc::downgrade(entry)),
            failed: entry.exit_code.is_some_and(|code| code != 0),
            status,
            truncated,
            // A terminal can report arbitrary text as a command.
            original: None,
            summary_span: None,
            health_counters: None,
        })
    }

    pub(super) fn report_sample(report: &TriageReport, index: usize) -> Option<Self> {
        use w11term::ssh::TriageSampleStatus;
        use w11term::triage_comparison::status_label;
        // Keep only the local probe label for pairing. Neither stream
        // nor the editable result can grant a rerun action.
        let probe = TriageReport::recheck_label(&report.recheck_command(index)?)?;
        let sample = report.collection.samples.get(index)?;
        let mut status = status_label(sample.status).to_owned();
        if let Some(code) = sample.exit_status {
            status.push_str(&format!(" · Exit {code}"));
        }
        let label = format!("Original report · {} · {status}", sample.id);
        let mut text = label.clone();
        if let Some(source) = sample.fallback_source() {
            text.push_str(&format!("\n{}", crate::app::triage::fallback_label(source)));
        }
        stream(
            &mut text,
            "stdout",
            &sample.stdout.text,
            sample.stdout.at_byte_limit,
        );
        stream(
            &mut text,
            "stderr",
            &sample.stderr.text,
            sample.stderr.at_byte_limit,
        );
        let timing = sample
            .started_unix_ms
            .and_then(command_history::timestamp_label)
            .map_or_else(
                || "Original triage capture".into(),
                |t| format!("Collected {t}"),
            );
        Some(Self {
            ticket: Arc::new(()),
            label,
            local_name: String::new(),
            timing,
            text: visible(&text).replace('\n', "\r"),
            included: false,
            staged: Staged::No,
            shared_lines: Default::default(),
            source: Origin::Report(index, probe),
            failed: sample.status != TriageSampleStatus::Ok,
            status,
            truncated: sample.stdout.at_byte_limit
                || sample.stderr.at_byte_limit
                || matches!(
                    sample.status,
                    TriageSampleStatus::OutputLimit
                        | TriageSampleStatus::Incomplete
                        | TriageSampleStatus::TimedOut
                ),
            original: None,
            summary_span: None,
            health_counters: None,
        })
    }

    pub(super) fn health(text: String, timing: String) -> Self {
        Self {
            ticket: Arc::new(()),
            label: "SSH Health snapshot".into(),
            local_name: String::new(),
            timing,
            text: text.replace('\n', "\r"),
            included: true,
            staged: Staged::No,
            shared_lines: Default::default(),
            source: Origin::Health,
            failed: false,
            status: "SSH Health".into(),
            truncated: false,
            original: None,
            summary_span: None,
            health_counters: None,
        }
    }

    fn set_included(&mut self, included: bool) -> bool {
        if self.included == included {
            return false;
        }
        self.included = included;
        // A new explicit selection is for the next attachment.
        if self.staged == Staged::Yes {
            self.staged = Staged::Reselected;
        }
        true
    }

    pub(super) fn heading(&self) -> String {
        let name = self.local_name.trim();
        if name.is_empty() {
            self.label.clone()
        } else if self.partial() {
            format!("Partial · {}", approval_text_preview(name, 64))
        } else {
            format!("{} · {}", approval_text_preview(name, 64), self.status)
        }
    }

    pub(super) fn can_append(&self) -> bool {
        self.staged == Staged::No
    }

    pub(super) fn shared_lines(&self) -> Option<&std::collections::BTreeSet<usize>> {
        // A full result, cropped copy, comparison or changed source has no
        // reliable mapping back to the original rows.
        (self.can_append() || !self.shared_lines.is_empty()).then_some(&self.shared_lines)
    }

    pub(super) fn full_text(&self) -> String {
        visible(&self.text)
    }

    pub(super) fn shell_id(&self) -> Option<u64> {
        match self.source {
            Origin::Shell(id, _) => Some(id),
            _ => None,
        }
    }

    pub(super) fn retained_shell(
        &self,
        history: &std::collections::VecDeque<Arc<CompletedCommand>>,
    ) -> Option<Arc<CompletedCommand>> {
        let Origin::Shell(_, original) = &self.source else {
            return None;
        };
        let command = original.upgrade()?;
        // An older frame may still hold the allocation after eviction.
        history
            .iter()
            .any(|current| Arc::ptr_eq(current, &command))
            .then_some(command)
    }

    pub(super) fn can_recheck(&self) -> bool {
        self.original.is_some()
    }

    pub(super) fn is_health(&self) -> bool {
        matches!(self.source, Origin::Health)
    }

    pub(super) fn check_key(&self) -> Option<CheckKey> {
        match self.source {
            Origin::Health => Some(CheckKey::Health),
            Origin::Check => self.command().map(CheckKey::Command),
            Origin::Shell(..) | Origin::Report(..) => None,
        }
    }

    // Match originals only in the comparison workflow. They are never
    // treated as a fresh check, a runnable command or a repeat candidate.
    pub(super) fn comparison_key(&self) -> Option<CheckKey> {
        if let Origin::Report(_, probe) = self.source {
            return Some(CheckKey::Probe(probe));
        }
        let key = self.check_key()?;
        if let CheckKey::Command(command) = &key
            && let Some(probe) = TriageReport::recheck_label(command)
        {
            return Some(CheckKey::Probe(probe));
        }
        Some(key)
    }

    pub(super) fn original_for(&self, current: &Self) -> bool {
        matches!(self.source, Origin::Report(..))
            && matches!(current.source, Origin::Check)
            && self.comparison_key() == current.comparison_key()
    }

    pub(super) fn command(&self) -> Option<Arc<str>> {
        let command = self.text.get(self.original.clone()?)?.replace('\r', "\n");
        ReviewedCheck::validate(&command).ok()?;
        Some(command.into())
    }

    pub(super) fn partial(&self) -> bool {
        self.status == super::progress::PARTIAL
    }

    // Only locally generated status metadata may leave the analysis view.
    pub(super) fn activity_status(&self) -> &str {
        if self.partial() {
            "partial"
        } else {
            &self.status
        }
    }

    fn label(text: &str, status: &str) -> String {
        let command = text
            .split(['\r', '\n'])
            .find(|line| !line.is_empty() && *line != super::progress::PARTIAL)
            .and_then(|line| line.strip_prefix(COMMAND))
            .filter(|command| !command.trim().is_empty())
            .unwrap_or("Edited check");
        let preview =
            approval_text_preview(TriageReport::recheck_label(command).unwrap_or(command), 100);
        if status == super::progress::PARTIAL {
            format!("Partial · {preview}")
        } else {
            format!("{preview} · {status}")
        }
    }
}

fn stream(text: &mut String, name: &str, data: &str, truncated: bool) {
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(name);
    if truncated {
        text.push_str(" · truncated");
    }
    if data.is_empty() {
        text.push_str(" · empty");
    } else {
        text.push('\n');
        text.push_str(data);
    }
}

pub(super) fn visible(text: &str) -> String {
    display_safe(text).replace("\r\n", "\n").replace('\r', "\n")
}

fn bookends(text: &str, budget: usize) -> String {
    // Even with 12 results each gets over 1 KiB. CRLF normalization can
    // shrink the input by half, so one budget of raw bytes per end suffices.
    let left = visible(&text[..text.floor_char_boundary(budget)]);
    let right = visible(&text[text.ceil_char_boundary(text.len().saturating_sub(budget))..]);
    let available = budget - OMITTED.len();
    let head = &left[..left.floor_char_boundary(available / 2)];
    let tail =
        &right[right.ceil_char_boundary(right.len().saturating_sub(available.div_ceil(2)))..];
    // Prefer whole sample rows. For a long unbroken line keep a fragment
    // instead of spending the entire allowance on just its header.
    let head = head
        .rsplit_once('\n')
        .map(|(s, _)| s)
        .filter(|s| s.len() >= head.len() / 2)
        .unwrap_or(head);
    let tail = tail
        .split_once('\n')
        .map(|(_, s)| s)
        .filter(|s| s.len() >= tail.len() / 2)
        .unwrap_or(tail);
    format!("{head}{OMITTED}{tail}")
}

impl Results {
    pub(super) fn measure_health(
        &mut self,
        entry: &mut Entry,
        counters: Option<Box<ActivityCounters>>,
        timed_start: Option<Box<ActivityCounters>>,
    ) -> bool {
        // Consume the previous baseline even if the latest pair is incomparable.
        // A removed or edited result must never resurface on a later capture.
        let previous = self
            .entries
            .iter_mut()
            .rev()
            .find_map(|e| e.health_counters.take());
        // A timed check always has its own fresh baseline. Retire the
        // preceding manual reading even when the timed pair is incomparable.
        let before = timed_start.or(previous);
        entry.health_counters = counters;
        let Some(interval) = entry
            .health_counters
            .as_deref()
            .zip(before.as_deref())
            .and_then(|(current, previous)| current.since(previous))
        else {
            return false;
        };
        entry.text.push('\r');
        let start = entry.text.len();
        entry
            .text
            .push_str(&super::reading::interval_label(interval));
        entry.summary_span = Some(start..entry.text.len());
        true
    }

    pub(super) fn contains_sample(&self, index: usize) -> bool {
        self.entries
            .iter()
            .any(|entry| matches!(entry.source, Origin::Report(i, _) if i == index))
    }

    pub(super) fn contains_capture(&self, id: u64) -> bool {
        self.capture_ticket(id).is_some()
    }

    pub(super) fn capture_pair(&self, [before, after]: [u64; 2]) -> Option<[(usize, &Entry); 2]> {
        if before == after {
            return None;
        }
        let lookup = |id| {
            self.entries
                .iter()
                .enumerate()
                .find(|(_, entry)| entry.shell_id() == Some(id))
        };
        Some([lookup(before)?, lookup(after)?])
    }

    pub(super) fn capture_ticket(&self, id: u64) -> Option<&Arc<()>> {
        self.entries
            .iter()
            .find(|entry| entry.shell_id() == Some(id))
            .map(|entry| &entry.ticket)
    }

    pub(super) fn is_full(&self) -> bool {
        self.entries.len() >= MAX_CHECKS
    }

    pub(super) fn push(&mut self, command: &str, check: ReviewedCheck) -> Result<(), String> {
        if self.is_full() {
            return Err(format!(
                "Scratchpad holds {MAX_CHECKS} results. Remove a result before running another check."
            ));
        }
        let status = super::progress::status(&check);
        // Keep the partial marker at the front even for a long excerpted command.
        let mut text = if check.partial {
            format!("{status}\n{COMMAND}{command}")
        } else {
            format!("{COMMAND}{command}\n{status}")
        };
        // Summarize once so edits and redactions cannot be reconstructed
        // when the user selects, excerpts or sends this reading later.
        let observation = super::intervals::summarize(command, &check);
        let summary_span = observation.as_ref().map(|summary| {
            text.push('\n');
            let start = text.len();
            text.push_str(&summary.text);
            start..text.len()
        });
        stream(&mut text, "stdout", &check.stdout, check.stdout_truncated);
        stream(&mut text, "stderr", &check.stderr, check.stderr_truncated);
        let text = display_safe(&text)
            .replace("\r\n", "\r")
            .replace('\n', "\r");
        let start = COMMAND.len() + if check.partial { status.len() + 1 } else { 0 };
        let range = start..start + command.len();
        let original = (ReviewedCheck::validate(command).is_ok()
            && text
                .get(range.clone())
                .is_some_and(|s| s.replace('\r', "\n") == command))
        .then_some(range);
        self.entries.push(Entry {
            ticket: Arc::new(()),
            label: observation.and_then(|item| item.label).map_or_else(
                || Entry::label(&text, &status),
                |label| format!("{label} · {status}"),
            ),
            local_name: String::new(),
            timing: format!(
                "Collected {} · Elapsed {}",
                command_history::timestamp_label(check.collected_unix_ms)
                    .unwrap_or_else(|| "time unavailable".into()),
                command_history::elapsed_label(check.elapsed_ms)
            ),
            text,
            included: !check.partial,
            staged: Staged::No,
            shared_lines: Default::default(),
            source: Origin::Check,
            failed: check.exit_status.is_some_and(|code| code != 0),
            status,
            truncated: check.stdout_truncated || check.stderr_truncated,
            original,
            summary_span,
            health_counters: None,
        });
        Ok(())
    }

    fn entry_mut(&mut self, ticket: &Arc<()>) -> Option<&mut Entry> {
        self.entries
            .iter_mut()
            .find(|entry| Arc::ptr_eq(&entry.ticket, ticket))
    }

    pub(super) fn rename(&mut self, ticket: &Arc<()>, value: &str) {
        if let Some(entry) = self.entry_mut(ticket) {
            entry.local_name = value.chars().filter(|c| !c.is_control()).take(64).collect();
        }
    }

    pub(super) fn edit(&mut self, ticket: &Arc<()>, text: String) -> bool {
        let Some(entry) = self.entry_mut(ticket).filter(|e| e.text != text) else {
            return false;
        };
        // Do not keep a separate copy of command arguments after redaction.
        // Also compare the boundary so appending an argument to the command
        // cannot leave an action for a different, shorter line on screen.
        if let Some(range) = &entry.original {
            let end = range.end + usize::from(entry.text.as_bytes().get(range.end) == Some(&b'\r'));
            if !text.starts_with(&entry.text[..end]) {
                entry.original = None;
            }
        }
        if matches!(entry.source, Origin::Check) {
            entry.label = Entry::label(&text, &entry.status);
        }
        // A change to the source or summary can invalidate the original
        // measurement. Only the user's edited result can be staged now.
        entry.summary_span = None;
        entry.health_counters = None;
        entry.shared_lines.clear();
        entry.text = text;
        true
    }

    pub(super) fn include(&mut self, ticket: &Arc<()>, included: bool) -> bool {
        self.entry_mut(ticket)
            .is_some_and(|entry| entry.set_included(included))
    }

    // Report the last attempt, even a stopped or unchecked one. Rebuild from
    // intact approved headers so edits and cleanup immediately retire matches.
    pub(super) fn choice_statuses(&self) -> std::collections::HashMap<Arc<str>, String> {
        let mut statuses = std::collections::HashMap::new();
        for (index, entry) in self.entries.iter().enumerate() {
            let Some(CheckKey::Command(command)) = entry.check_key() else {
                continue;
            };
            let mut status = format!("Result {} · {}", index + 1, entry.activity_status());
            if entry.truncated {
                status.push_str(" · truncated");
            }
            statuses.insert(command, status);
        }
        statuses
    }

    // Rank distinct checks by their newest eligible reading, whether or not
    // a second sample is available for comparison.
    fn latest_by_check(&self) -> Vec<(usize, Option<usize>)> {
        let mut readings: Vec<(CheckKey, usize, Option<usize>)> = Vec::new();
        for (index, entry) in self.entries.iter().enumerate().rev() {
            if !entry.finished() {
                continue;
            }
            let Some(check) = entry.check_key() else {
                continue;
            };
            if let Some((_, _, earlier)) = readings.iter_mut().find(|(key, ..)| *key == check) {
                earlier.get_or_insert(index);
            } else {
                readings.push((check, index, None));
            }
        }
        readings
            .into_iter()
            .map(|(_, latest, previous)| (latest, previous))
            .collect()
    }

    // Latest eligible recheck first. The report may have been kept after
    // its recheck, so the positions alone cannot establish baseline order.
    fn report_pairs(&self) -> Vec<(usize, usize)> {
        let mut pairs = Vec::new();
        for (before, entry) in self.entries.iter().enumerate() {
            if !matches!(entry.source, Origin::Report(..)) || !entry.finished() {
                continue;
            }
            if let Some(after) = self
                .entries
                .iter()
                .rposition(|current| current.finished() && entry.original_for(current))
            {
                pairs.push((before, after));
            }
        }
        pairs.sort_unstable_by_key(|&(_, after)| std::cmp::Reverse(after));
        pairs
    }

    pub(super) fn selection_options(&self) -> [(Group, &'static str, bool); 6] {
        let reports = self.report_pairs().len();
        let latest = self.latest_by_check();
        let count = latest
            .iter()
            .filter(|(_, earlier)| earlier.is_some())
            .count();
        let pairs = if count > ReviewedCheck::MAX_GROUP {
            "Select latest 3 pairs"
        } else {
            "Select latest pairs"
        };
        [
            (
                Group::Finished,
                "Select finished results",
                self.entries.iter().any(Entry::finished),
            ),
            (
                Group::Failed,
                "Select failed results",
                self.entries.iter().any(|e| e.finished() && e.failed),
            ),
            (Group::Latest, "Select latest per check", !latest.is_empty()),
            (Group::LatestPairs, pairs, count > 0),
            (
                Group::ReportPairs,
                if reports > ReviewedCheck::MAX_GROUP {
                    "Select latest 3 report pairs"
                } else {
                    "Select report pairs"
                },
                reports > 0,
            ),
            (
                Group::None,
                "Clear selection",
                self.entries.iter().any(|e| e.included),
            ),
        ]
    }

    pub(super) fn select_group(&mut self, group: Group) -> bool {
        let mut selected = [false; MAX_CHECKS];
        match group {
            Group::Latest => {
                for (index, _) in self.latest_by_check() {
                    selected[index] = true;
                }
            }
            Group::LatestPairs => {
                for (before, after) in self
                    .latest_by_check()
                    .into_iter()
                    .filter_map(|(after, before)| Some((before?, after)))
                    .take(ReviewedCheck::MAX_GROUP)
                {
                    selected[before] = true;
                    selected[after] = true;
                }
            }
            Group::ReportPairs => {
                for (before, after) in self
                    .report_pairs()
                    .into_iter()
                    .take(ReviewedCheck::MAX_GROUP)
                {
                    selected[before] = true;
                    selected[after] = true;
                }
            }
            Group::Finished | Group::Failed => {
                for (flag, entry) in selected.iter_mut().zip(&self.entries) {
                    *flag = entry.finished() && (matches!(group, Group::Finished) || entry.failed);
                }
            }
            Group::None => {}
        }
        if !matches!(group, Group::None) && !selected.contains(&true) {
            return false;
        }
        let mut changed = false;
        for (entry, included) in self.entries.iter_mut().zip(selected) {
            changed |= entry.set_included(included);
        }
        changed
    }

    pub(super) fn stage_selection(&mut self) {
        for entry in &mut self.entries {
            entry.staged = if entry.included {
                Staged::Yes
            } else {
                Staged::No
            };
        }
    }

    pub(super) fn stage_summaries(&mut self) {
        self.stage_selection();
        for entry in self.entries.iter_mut().filter(|e| e.included) {
            // Use the exact generated span, never a heading from remote output.
            // A summary can be masked independently of its raw counters.
            if let Some(span) = entry.summary_span.clone()
                && let Some(summary) = entry.text.get(span.clone())
            {
                let first = 1 + super::search::breaks(&entry.text[..span.start]);
                entry
                    .shared_lines
                    .extend(first..=first + super::search::breaks(summary));
            }
        }
    }

    pub(super) fn stage_match(&mut self, ticket: &Arc<()>) {
        // An attachment can contain excerpts from several different checks.
        if let Some(entry) = self.entry_mut(ticket) {
            entry.staged = Staged::Yes;
        }
    }

    pub(super) fn cover_lines(&mut self, ticket: &Arc<()>, rows: Vec<usize>) {
        if let Some(entry) = self.entry_mut(ticket) {
            entry.shared_lines.extend(rows);
        }
    }

    pub(super) fn finish_selection(&mut self, sent: bool) -> bool {
        let mut changed = false;
        for entry in &mut self.entries {
            entry.shared_lines.clear();
            if std::mem::take(&mut entry.staged) == Staged::Yes && sent && entry.included {
                entry.included = false;
                changed = true;
            }
        }
        changed
    }

    pub(super) fn remove(&mut self, ticket: &Arc<()>) -> bool {
        let Some(index) = self
            .entries
            .iter()
            .position(|e| Arc::ptr_eq(&e.ticket, ticket))
        else {
            return false;
        };
        self.entries.remove(index);
        true
    }

    pub(super) fn count_for(&self, scope: Scope) -> usize {
        self.entries.iter().filter(|e| scope.matches(e)).count()
    }

    pub(super) fn remove_group(&mut self, scope: Scope) {
        // Preserve each survivor's identity and relationship to the staged copy.
        self.entries.retain(|e| !scope.matches(e));
    }

    fn selected(&self, eligible: impl Fn(&Entry) -> bool) -> Result<Vec<(usize, &str)>, String> {
        let mut selected = Vec::new();
        for (index, entry) in self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.included && eligible(e))
        {
            if entry.text.trim().is_empty() {
                return Err(format!(
                    "Result {} is empty. Add text or uncheck it.",
                    index + 1
                ));
            }
            selected.push((index, entry.text.as_str()));
        }
        if selected.is_empty() {
            return Err("Select at least one scratchpad result.".into());
        }
        Ok(selected)
    }

    pub(super) fn mixed_summaries(&self) -> Option<(usize, usize)> {
        let mut selected = 0;
        let mut ready = 0;
        for entry in self.entries.iter().filter(|entry| entry.included) {
            selected += 1;
            ready += usize::from(entry.summary_span.is_some());
        }
        (ready > 0 && ready < selected).then_some((ready, selected))
    }

    pub(super) fn summaries(&self, limit: usize) -> Option<String> {
        let mut text = String::new();
        for (i, entry) in self.entries.iter().enumerate().filter(|(_, e)| e.included) {
            let summary = entry.text.get(entry.summary_span.clone()?)?;
            if !text.is_empty() {
                text.push_str(SEPARATOR);
            }
            write!(text, "Result {} · {}", i + 1, visible(summary)).ok()?;
            if text.len() > limit {
                return None;
            }
        }
        (!text.is_empty()).then_some(text)
    }

    pub(super) fn selected_edits(&self) -> Option<Vec<&str>> {
        Some(
            self.selected(|_| true)
                .ok()?
                .into_iter()
                .map(|(_, text)| text)
                .collect(),
        )
    }

    pub(super) fn combined(&self, limit: usize) -> Result<String, String> {
        Self::combine(&self.selected(|_| true)?, limit)
    }

    pub(super) fn additions(&self, limit: usize) -> Result<(Vec<usize>, String), String> {
        let new = self.selected(Entry::can_append)?;
        let text = Self::combine(&new, limit)?;
        Ok((new.into_iter().map(|(index, _)| index).collect(), text))
    }

    fn combine(rows: &[(usize, &str)], limit: usize) -> Result<String, String> {
        let mut combined = String::new();
        for &(index, source) in rows {
            // A pasted edit may be arbitrarily large. Only CRLF normalization
            // can shrink it. Avoid allocating an escaped copy if it cannot fit.
            let bytes = context::input_bytes(source);
            if bytes > limit {
                return Err(format!(
                    "Result {} is at least {bytes} bytes. Raise the limit above {} KiB, shorten it or uncheck it.",
                    index + 1,
                    limit / 1024
                ));
            }
            // Never reconstruct commands or streams from the original check.
            let text = visible(source);
            if !combined.is_empty() {
                combined.push_str(SEPARATOR);
            }
            let bytes = combined.len() + text.len();
            if bytes > limit {
                return Err(format!(
                    "Selected results exceed {} KiB ({bytes} bytes through result {}). Raise the limit, shorten or uncheck a result.",
                    limit / 1024,
                    index + 1
                ));
            }
            combined.push_str(&text);
        }
        Ok(combined)
    }

    pub(super) fn excerpt(&self, limit: usize) -> Result<String, String> {
        let mut pending = self.selected(|_| true)?;
        let mut remaining = limit - SEPARATOR.len() * (pending.len() - 1);
        let mut pieces = vec![String::new(); self.entries.len()];
        // Finish short entries first, returning their unused share to the
        // others. If everything fits, all entries are retained verbatim.
        while !pending.is_empty() {
            let count = pending.len();
            let share = remaining / count;
            pending.retain(|&(index, source)| {
                if source.len() > 2 * share {
                    return true;
                }
                let text = visible(source);
                if text.len() > share {
                    return true;
                }
                remaining -= text.len();
                pieces[index] = text;
                false
            });
            if pending.len() == count {
                for (index, source) in pending {
                    pieces[index] = bookends(source, share);
                }
                break;
            }
        }
        pieces.retain(|s| !s.is_empty());
        Ok(pieces.join(SEPARATOR))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(stdout: &str, stderr: &str, exit_status: Option<u32>) -> ReviewedCheck {
        ReviewedCheck {
            collected_unix_ms: 1_788_888_888_000,
            elapsed_ms: 1_250,
            stdout: stdout.into(),
            stderr: stderr.into(),
            stdout_truncated: false,
            stderr_truncated: false,
            partial: false,
            exit_status,
        }
    }

    #[test]
    fn paired_counter_summary_requires_complete_success_and_respects_edits() {
        let cpu = super::super::intervals::CPU;
        let rows = concat!(
            "cpu 0 0 0 0 0 0 0 0 0 0\ncpu0 0 0 0 0 0 0 0 0 0 0\n",
            "cpu 1 0 0 3 0 0 0 0 0 0\ncpu0 1 0 0 3 0 0 0 0 0 0\n"
        );
        let mut results = Results::default();
        let success = || check(rows, "", Some(0));
        for (cmd, reading) in [
            ("cat /proc/stat", success()),
            (cpu, check(rows, "", None)),
            (cpu, check(rows, "", Some(1))),
            (cpu, check(rows, "warning", Some(0))),
            (cpu, check(rows.trim_end(), "", Some(0))),
            (
                cpu,
                ReviewedCheck {
                    partial: true,
                    ..success()
                },
            ),
            (
                cpu,
                ReviewedCheck {
                    stdout_truncated: true,
                    ..success()
                },
            ),
            (
                cpu,
                ReviewedCheck {
                    stderr_truncated: true,
                    ..success()
                },
            ),
        ] {
            results.push(cmd, reading).unwrap();
        }
        assert!(
            results
                .entries
                .iter()
                .all(|e| !e.text.contains("Local interval"))
        );
        let mut results = Results::default();
        results.push(cpu, success()).unwrap();
        let entry = &results.entries[0];
        assert_eq!(entry.command().as_deref(), Some(cpu));
        assert!(entry.text.contains("\rLocal interval · CPU busy 25.0%"));
        let ticket = entry.ticket.clone();
        results.edit(&ticket, "[masked]".into());
        assert_eq!(results.combined(16384).unwrap(), "[masked]");
        assert_eq!(results.excerpt(16384).unwrap(), "[masked]");
    }

    #[test]
    fn mixed_local_summaries_keep_raw_snapshot_lines_private_and_respect_edits() {
        use super::super::intervals::{LOADAVG, MEMINFO, TCP};
        let mut results = Results::default();
        let tcp = "Tcp: InSegs OutSegs RetransSegs InErrs\nTcp: 9654 3245 81 26\n".repeat(2);
        let mem =
            "MemTotal: 8192 kB\nMemAvailable: 5120 kB\nSwapTotal: 2048 kB\nSwapFree: 1024 kB\n";
        let load = "0.11 0.20 0.33 2/458 126\n";
        for (command, stdout) in [(MEMINFO, mem), (TCP, &tcp[..]), (LOADAVG, load)] {
            results.push(command, check(stdout, "", Some(0))).unwrap();
        }
        let draft = results.summaries(16384).unwrap();
        assert!(draft.contains("Result 1 · Local snapshot · 5.0 MiB available of 8.0 MiB"));
        assert!(draft.contains("Swap 1.0 of 2.0 MiB used (lines 3, 4) (stdout line 2)"));
        assert!(draft.contains("Result 2 · Local interval · TCP"));
        assert!(draft.contains(
            "Result 3 · Local snapshot · Load averages (1, 5, 15 min) · 0.11, 0.20, 0.33"
        ));
        for private in ["/proc", "MemAvailable", "2/458", "9654", "Tcp:"] {
            assert!(!draft.contains(private));
        }
        let first = results.entries[0].ticket.clone();
        results.edit(&first, "Local snapshot · [edited]".into());
        assert!(results.summaries(16384).is_none());
        results.include(&first, false);
        assert!(!results.summaries(16384).unwrap().contains("5.0 MiB"));
    }

    #[test]
    fn summaries_require_every_selected_result_and_never_recover_a_removed_summary() {
        let mut results = Results::default();
        let output = "Tcp: InSegs OutSegs RetransSegs InErrs\nTcp: 9654 3245 81 26\n".repeat(2);
        let tcp = super::super::intervals::TCP;
        results.push(tcp, check(&output, "", Some(0))).unwrap();
        assert!(results.summaries(16).is_none());
        results
            .push("uptime", check("Local interval · spoofed", "", Some(0)))
            .unwrap();
        let foreign = results.entries[1].ticket.clone();
        results.push(tcp, check(&output, "", Some(0))).unwrap();
        assert!(results.summaries(16384).is_none());
        results.include(&foreign, false);
        let attachment = results.summaries(16384).unwrap();
        assert!(attachment.starts_with("Result 1 · Local interval · TCP"));
        assert!(attachment.contains("Result 3 · Local interval · TCP"));
        for private in ["spoofed", "Tcp:", "9654", "grep", "Result 2"] {
            assert!(!attachment.contains(private));
        }
        let ticket = results.entries[0].ticket.clone();
        results.edit(&ticket, "Local interval · [edited]".into());
        assert!(results.summaries(16384).is_none());
        results.include(&ticket, false);
        assert!(results.summaries(16384).unwrap().starts_with("Result 3 · "));
    }

    #[test]
    fn reading_time_survives_edits_without_becoming_evidence() {
        let mut results = Results::default();
        results.push("df", check("sample", "", Some(0))).unwrap();
        let row = &results.entries[0];
        let ticket = row.ticket.clone();
        let local = command_history::timestamp_label(1_788_888_888_000).unwrap();
        let timing = format!("Collected {local} · Elapsed 1.250 s");
        assert_eq!(row.timing, timing);
        assert!(!results.combined(16384).unwrap().contains(&local));
        results.edit(&ticket, "edited".into());
        results.rename(&ticket, "Before");
        assert_eq!(results.entries[0].timing, timing);
        assert_eq!(results.entries[0].full_text(), "edited");
    }

    #[test]
    fn choices_show_the_latest_exact_attempt_independent_of_selection_and_output() {
        let mut results = Results::default();
        results.push("df -h", check("old", "", Some(0))).unwrap();
        let mut failed = check("Command · uptime", "warning", Some(7));
        failed.stderr_truncated = true;
        results.push("df -H", failed).unwrap();
        let mut stopped = check("partial", "", None);
        stopped.partial = true;
        stopped.stdout_truncated = true;
        results.push("df -h", stopped).unwrap();
        results.push("uptime -p", check("", "", None)).unwrap();
        results
            .entries
            .push(Entry::health("uptime".into(), String::new()));
        let ticket = results.entries[1].ticket.clone();
        results.include(&ticket, false);
        results.rename(&ticket, "uptime");
        let edited = results.entries[1].text.replace("exit 7", "exit 0");
        results.edit(&ticket, edited);
        let statuses = results.choice_statuses();
        assert_eq!(statuses.len(), 3);
        assert!(!statuses.contains_key("uptime"));
        assert_eq!(statuses["df -H"], "Result 2 · exit 7 · truncated");
        assert_eq!(statuses["df -h"], "Result 3 · partial · truncated");
        assert_eq!(statuses["uptime -p"], "Result 4 · exit status unavailable");
        assert!(!results.entries[1].included && !results.entries[2].included);
    }

    #[test]
    fn choice_status_tracks_result_numbers_and_cannot_restore_redacted_commands() {
        let mut results = Results::default();
        results.push("df", check("", "", Some(1))).unwrap();
        results.push("uptime", check("", "", Some(0))).unwrap();
        let ticket = results.entries[1].ticket.clone();
        let first = results.entries[0].ticket.clone();
        assert!(results.remove(&first));
        assert_eq!(results.choice_statuses()["uptime"], "Result 1 · exit 0");
        let original = results.entries[0].text.clone();
        results.edit(&ticket, original.replace("uptime", "uptime -p"));
        assert!(results.choice_statuses().is_empty());
        results.edit(&ticket, original);
        assert!(results.choice_statuses().is_empty());
    }

    #[test]
    fn latest_pairs_use_exact_approved_headers_and_finished_samples_only() {
        let mut results = Results::default();
        for cmd in ["df -h", "df -H", "df -h", "df -h", "df -H"] {
            results.push(cmd, check("old", "", Some(0))).unwrap();
        }
        let ticket = results.entries[3].ticket.clone();
        let old = results.entries[3].text.clone();
        results.edit(&ticket, "masked".into());
        results.edit(&ticket, old);
        let mut partial = check("partial", "", None);
        partial.partial = true;
        results.push("df -h", partial).unwrap();
        results.push("df -H", check("", "error", Some(7))).unwrap();
        results.push("uptime", check("df -H", "", None)).unwrap();
        for entry in &mut results.entries {
            entry.local_name = "same label".into();
        }
        let output = results.entries[2].text.replace("old", "new");
        results.edit(&results.entries[2].ticket.clone(), output);
        assert!(results.select_group(Group::Latest));
        for (index, entry) in results.entries.iter().enumerate() {
            assert_eq!(entry.included, matches!(index, 2 | 6 | 7));
        }
        assert!(results.select_group(Group::LatestPairs));
        let pairs = results.pairs().unwrap();
        assert_eq!(pairs[0].map(|(index, _)| index), [0, 2]);
        assert_eq!(pairs[1].map(|(index, _)| index), [4, 6]);
    }

    #[test]
    fn health_and_commands_with_the_same_text_are_distinct_checks() {
        let mut results = Results::default();
        for i in 0..3 {
            if i != 0 {
                results
                    .push("SSH Health snapshot", check("same", "", Some(0)))
                    .unwrap();
            }
            let mut health = Entry::health("sample".into(), "local".into());
            // Even an edited copy of a command header cannot change the source.
            health.text = "Command · SSH Health snapshot\rsame".into();
            assert!(health.command().is_none());
            results.entries.push(health);
        }
        results
            .entries
            .push(Entry::health("  ".into(), "local".into()));
        assert!(results.select_group(Group::Latest));
        for (i, entry) in results.entries.iter().enumerate() {
            assert_eq!(entry.included, matches!(i, 3 | 4));
        }
        assert!(results.select_group(Group::LatestPairs));
        let pairs = results.pairs().unwrap();
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0].map(|(i, _)| i), [1, 3]);
        assert_eq!(pairs[1].map(|(i, _)| i), [2, 4]);
    }

    #[test]
    fn rank_pairs_by_the_latest_reading_and_limit_selection_to_three() {
        let mut results = Results::default();
        for cmd in ["a", "b", "c", "d", "b", "d", "c", "a", "e"] {
            results.push(cmd, check("", "", Some(0))).unwrap();
        }
        assert!(results.select_group(Group::Latest));
        for (index, entry) in results.entries.iter().enumerate() {
            assert_eq!(entry.included, index >= 4);
        }
        assert!(
            results
                .selection_options()
                .iter()
                .any(|(_, label, enabled)| { *label == "Select latest 3 pairs" && *enabled })
        );
        assert!(results.select_group(Group::LatestPairs));
        assert_eq!(results.pairs().unwrap().len(), 3);
        for (i, item) in results.entries.iter().enumerate() {
            assert_eq!(item.included, !matches!(i, 1 | 4 | 8));
        }
    }

    #[test]
    fn newest_per_check_keeps_the_last_complete_reading_if_a_retry_is_partial() {
        let mut results = Results::default();
        results.push("uptime", check("one", "", Some(0))).unwrap();
        results.push("uptime", check("two", "", Some(0))).unwrap();
        let mut partial = check("three", "", None);
        partial.partial = true;
        results.push("uptime", partial).unwrap();
        results.select_group(Group::None);
        assert!(results.select_group(Group::Latest));
        assert!(results.entries[1].included);
        assert!(!results.entries[0].included && !results.entries[2].included);
        assert!(!results.select_group(Group::Latest));
    }

    #[test]
    fn select_by_recorded_exit_code_without_reading_output_or_losing_staged_edits() {
        let mut results = Results::default();
        results.push("one", check("exit 42", "", Some(0))).unwrap();
        results.push("two", check("ok", "", Some(7))).unwrap();
        results.push("three", check("exit 7", "", None)).unwrap();
        let mut partial = check("partial", "", None);
        partial.partial = true;
        results.push("four", partial).unwrap();
        results.stage_selection();
        let chosen = |r: &Results| r.entries.iter().map(|e| e.included).collect::<Vec<_>>();
        assert!(results.select_group(Group::Failed));
        assert_eq!(chosen(&results), [false, true, false, false]);
        assert!(results.select_group(Group::Finished));
        assert_eq!(chosen(&results), [true, true, true, false]);
        assert!(results.finish_selection(true));
        assert_eq!(chosen(&results), [true, false, true, false]);
        let failed = results.entries[1].ticket.clone();
        results.edit(&failed, "  ".into());
        assert!(!results.select_group(Group::Failed));
        assert_eq!(chosen(&results), [true, false, true, false]);
        assert!(results.select_group(Group::None));
        assert_eq!(chosen(&results), [false; 4]);
        assert_eq!(results.entries.len(), 4);
    }

    #[test]
    fn a_short_excerpt_keeps_the_partial_warning_even_with_a_long_command() {
        let mut results = Results::default();
        for _ in 0..MAX_CHECKS {
            let mut partial = check(&"x".repeat(4096), "", None);
            partial.partial = true;
            results.push(&"a".repeat(3000), partial).unwrap();
        }
        assert!(results.excerpt(16384).is_err());
        for entry in &mut results.entries {
            assert!(entry.label.starts_with("Partial · "));
            entry.included = true;
        }
        let excerpt = results.excerpt(16384).unwrap();
        assert_eq!(
            excerpt.matches(super::super::progress::PARTIAL).count(),
            MAX_CHECKS
        );
        assert!(excerpt.len() <= 16384);
    }

    #[test]
    fn repeat_uses_exact_multiline_header_and_drops_it_permanently_after_a_change() {
        for partial in [true, false] {
            for command in ["uptime", "echo 雪\nprintf 'x\\n'\n", "echo 1\necho 2"] {
                let mut results = Results::default();
                let mut sample = check("Command · simulated\nsecret", "stderr", None);
                sample.partial = partial;
                results.push(command, sample).unwrap();
                let entry = &results.entries[0];
                let ticket = entry.ticket.clone();
                assert_eq!(entry.command().as_deref(), Some(command));
                let original = entry.text.clone();
                let edited = original.replace("secret", "masked");
                assert!(results.edit(&ticket, edited.clone()));
                assert_eq!(results.entries[0].command().as_deref(), Some(command));
                let changed = edited.replacen("Command · ", "Command · new ", 1);
                assert!(results.edit(&ticket, changed));
                assert!(results.entries[0].command().is_none());
                assert!(results.edit(&ticket, original));
                assert!(!results.entries[0].can_recheck());
            }
        }
    }

    #[test]
    fn extending_a_line_or_inserting_a_lookalike_header_never_supplies_a_command() {
        for replacement in ["uptime -p", "uptimeX", "x\ruptime"] {
            let mut results = Results::default();
            results
                .push("uptime", check("Command · uptime", "", Some(0)))
                .unwrap();
            let entry = &results.entries[0];
            let ticket = entry.ticket.clone();
            let changed = entry.text.replacen("uptime", replacement, 1);
            assert!(results.edit(&ticket, changed));
            assert!(results.entries[0].command().is_none());
        }
    }

    #[test]
    fn selected_results_preserve_order_streams_and_missing_or_partial_data() {
        let mut results = Results::default();
        assert!(results.combined(16 * 1024).is_err());
        results
            .push("uptime -p", check("up 2 days\r\n", "", Some(0)))
            .unwrap();
        results
            .push("df -h", check("disk-result", "disk-warning", Some(7)))
            .unwrap();
        let mut partial = check("output", "warning", None);
        partial.stdout_truncated = true;
        partial.stderr_truncated = true;
        results.push("vmstat", partial).unwrap();
        assert!(results.entries.iter().all(|entry| entry.included));
        assert!(results.entries[1].label.contains("df -h · exit 7"));
        let text = results.combined(16 * 1024).unwrap();
        assert!(!text.contains('\r'));
        assert!(text.find("uptime -p").unwrap() < text.find("df -h").unwrap());
        assert!(text.contains("exit 0\nstdout\nup 2 days\nstderr · empty"));
        assert!(text.contains("exit 7\nstdout\ndisk-result\nstderr\ndisk-warning"));
        assert!(text.contains(
            "exit status unavailable\nstdout · truncated\noutput\nstderr · truncated\nwarning"
        ));
    }

    #[test]
    fn only_current_edits_are_combined_and_stale_controls_cannot_change_other_rows() {
        let mut results = Results::default();
        results
            .push("private", check("raw", "secret", Some(0)))
            .unwrap();
        results
            .push("omitted", check("other", "", Some(1)))
            .unwrap();
        let first = results.entries[0].ticket.clone();
        let second = results.entries[1].ticket.clone();
        assert!(results.include(&second, false));
        assert!(results.edit(&first, "[redacted]\r\nsummary".into()));
        assert_eq!(results.combined(16 * 1024).unwrap(), "[redacted]\nsummary");
        assert!(!results.entries[0].label.contains("private"));
        assert!(results.edit(&first, " ".into()));
        assert!(results.combined(16 * 1024).is_err());
        assert!(results.remove(&first));
        assert!(!results.remove(&first));
        assert!(!results.edit(&first, "late".into()));
        assert!(!results.include(&first, true));
        assert!(results.combined(16 * 1024).is_err());
        assert!(results.include(&second, true));
        assert!(results.combined(16 * 1024).unwrap().contains("other"));
        results.remove_group(Scope::All);
        assert_eq!(results.count_for(Scope::All), 0);
        assert!(!results.edit(&second, "late".into()));
    }

    #[test]
    fn size_counts_utf8_escaped_edits_and_separators_after_line_ending_normalization() {
        let mut results = Results::default();
        for _ in 0..2 {
            results.push("check", check("", "", Some(0))).unwrap();
        }
        let first = results.entries[0].ticket.clone();
        let second = results.entries[1].ticket.clone();
        let shown = "雪\n\\u{200b}\n\n";
        results.edit(&first, "雪\r\n\u{200b}".into());
        let fill = "x".repeat((16 * 1024) - shown.len());
        results.edit(&second, fill.clone());
        let full = results.combined(16 * 1024).unwrap();
        assert_eq!(full.len(), (16 * 1024));
        assert_eq!(full, format!("{shown}{fill}"));
        assert_eq!(results.excerpt(16 * 1024).unwrap(), full);
        let mut page = PageState::default();
        assert_eq!(page.prepare_text(&full), full.replace('\n', "\r"));
        assert!(page.status.is_none());
        results.edit(&second, format!("{fill}x"));
        assert!(results.combined(16 * 1024).unwrap_err().contains("16 KiB"));
        results.edit(&second, "x".repeat((16 * 1024) + 1));
        assert!(results.combined(16 * 1024).is_err());
        results.include(&second, false);
        assert_eq!(results.combined(16 * 1024).unwrap(), "雪\n\\u{200b}");
    }

    #[test]
    fn excerpts_preserve_both_ends_of_large_samples_and_reclaim_short_results_space() {
        let mut results = Results::default();
        for (command, row) in [
            ("vmstat 1 120", "cpu 0001 日本語\n"),
            ("mpstat 1 120", "cpu 0002 日本語\n"),
        ] {
            results
                .push(command, check(&row.repeat(1400), "late error", Some(7)))
                .unwrap();
        }
        results
            .push("uptime", check("short sample", "", Some(0)))
            .unwrap();
        let text = results.excerpt(16 * 1024).unwrap();
        assert!(text.len() <= (16 * 1024));
        assert_eq!(text.matches(OMITTED).count(), 2);
        assert_eq!(text.matches("late error").count(), 2);
        let (first, rest) = text.split_once("Command · mpstat 1 120").unwrap();
        let (second, last) = rest.split_once("Command · uptime").unwrap();
        assert!(first.starts_with("Command · vmstat 1 120\nexit 7\nstdout\n"));
        assert!(first.len() > 7900 && second.len() > 7900);
        assert!(first.contains(&format!("cpu 0001 日本語{OMITTED}cpu 0001 日本語")));
        assert!(second.contains(&format!("cpu 0002 日本語{OMITTED}cpu 0002 日本語")));
        assert_eq!(last, "\nexit 0\nstdout\nshort sample\nstderr · empty");
        assert!(results.combined(16 * 1024).is_err());
    }

    #[test]
    fn excerpts_use_only_current_checked_edits_even_for_huge_unbroken_lines() {
        let mut results = Results::default();
        assert!(results.excerpt(16 * 1024).is_err());
        results
            .push("secret", check("private", "", Some(0)))
            .unwrap();
        results
            .push("excluded", check("unselected", "", Some(1)))
            .unwrap();
        let first = results.entries[0].ticket.clone();
        let second = results.entries[1].ticket.clone();
        results.include(&second, false);
        let edit = format!("[redacted]\r\n\u{200b}{}末尾", "🦀".repeat(50000));
        results.edit(&first, edit.clone());
        let excerpt = results.excerpt(16 * 1024).unwrap();
        assert!(excerpt.starts_with("[redacted]\n\\u{200b}🦀"));
        assert!(excerpt.ends_with("🦀末尾"));
        assert!(excerpt.contains(OMITTED));
        assert!(excerpt.len() <= (16 * 1024));
        for hidden in ["secret", "private", "excluded", "unselected"] {
            assert!(!excerpt.contains(hidden));
        }
        assert_eq!(results.entries[0].text, edit);
        results.edit(&first, " ".into());
        assert!(results.excerpt(16 * 1024).is_err());
    }

    #[test]
    fn a_full_scratchpad_never_evicts_an_edited_result() {
        let mut results = Results::default();
        for _ in 0..MAX_CHECKS {
            results.push("uptime", check("", "", Some(0))).unwrap();
        }
        let first = results.entries[0].ticket.clone();
        results.edit(&first, "keep me".into());
        assert!(results.is_full());
        assert!(results.push("extra", check("", "", Some(0))).is_err());
        assert!(results.combined(16 * 1024).unwrap().starts_with("keep me"));
        assert!(results.remove(&first));
        assert!(!results.is_full());
        results.push("replacement", check("", "", Some(0))).unwrap();
        assert!(!results.remove(&first));
    }
}
