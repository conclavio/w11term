//! Volatile, tab-local history. Persistent copies and exports use completed() only.
use super::*;

mod view;

#[derive(Default)]
pub(super) struct Panel {
    ticket: Arc<()>,
    detail: Detail,
    // Text edits can be queued in a burst. Keep the field live for this visit
    // to the list, but retire the row actions on each change to the results.
    input: Arc<()>,
    query: String,
    results: std::collections::BTreeMap<u64, ResultRow>,
    error: Option<&'static str>,
}

struct ResultRow {
    index: usize,
    snippet: String,
    // Only answer text is available for quoting here. Searches can also
    // match other fields of the submitted exchange.
    reply_match: Option<std::ops::Range<usize>>,
}

impl Panel {
    fn filtered(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn visible(&self, id: u64) -> bool {
        !self.filtered() || self.results.contains_key(&id)
    }

    // Interrupted text can be read explicitly from the unfiltered list. Keep
    // it outside the completed-turn indices used for search and attachments.
    fn interrupted<'a>(&self, entry: &'a Analysis) -> Option<&'a streaming::InterruptedReply> {
        if self.filtered() {
            return None;
        }
        entry.draft.as_ref()?.interrupted_reply.as_ref()
    }

    fn filter(&mut self, query: String, recent: &[Analysis]) {
        if self.query == query {
            return;
        }
        self.ticket = Arc::new(());
        self.results.clear();
        self.error = None;
        self.query = query;
        if !self.filtered() {
            return;
        }
        let pattern = match literal_search(self.query.trim()) {
            Ok(pattern) => pattern,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        // Before the first reply even the original evidence is private draft text.
        for item in recent.iter().filter(|item| !item.turns.is_empty()) {
            let turns = item.turns.iter().map(Turn::parts);
            if let Some(hit) = matches::latest(&item.evidence, turns, &pattern) {
                self.results.insert(
                    item.id,
                    ResultRow {
                        index: hit.index,
                        snippet: hit.snippet,
                        reply_match: (hit.part == Some(SavedPart::Reply)
                            && passage::bounds(hit.text, hit.range.clone()).is_some())
                        .then_some(hit.range),
                    },
                );
            }
        }
    }
}

#[derive(Default)]
enum Detail {
    #[default]
    List,
    Preview(u64, usize, std::cell::OnceCell<View>),
    Interrupted(u64, std::cell::OnceCell<View>),
    Remove(Option<u64>),
}

#[derive(Clone)]
pub enum Change {
    Filter(String),
    Close,
    List,
    Resume(u64),
    Preview(u64),
    Step(bool),
    Attach(u64),
    QuoteMatch(u64),
    Remove(Option<u64>),
    Confirm(Option<u64>),
}

pub(super) struct Analysis {
    input_limit: openrouter::InputLimit,
    reply_limit: openrouter::ReplyLimit,
    scratchpad: scratchpad::State,
    pub(super) destination: provider::Destination,
    pub(super) saved_origin: Option<openrouter::saved::Origin>,
    pub(super) created_chat: Option<webui::Snapshot>,
    report: std::sync::Weak<TriageReport>,
    report_selection: Option<usize>,
    report_table: Option<citations::ReviewedTable>,
    report_bytes: Option<usize>,
    health_history: std::sync::Weak<()>,
    interval_source: Option<health_interval::Source>,
    memory_source: Option<memory::Source>,
    storage_source: Option<storage::Source>,
    process_key: Option<Arc<health::ReviewedProcesses>>,
    syscall_source: Option<syscalls::Source>,
    timing_source: Option<timings::Source>,
    compared_logs: Option<log_comparison::Source>,
    log_timeline: Option<log_timeline::Source>,
    cpu_comparison: Option<cpu_comparison::Source>,
    triage_changes: Option<triage_changes::Source>,
    watch_source: Option<watch::Source>,
    packet_source: Option<packets::Source>,
    cpu_source: Option<cpu::Source>,
    log_source: Option<u64>,
    output_source: Option<output::Source>,
    scrollback: Option<source::Scrollback>,
    comparison: Option<Arc<output::Comparison>>,
    group_difference: Option<host_groups::GroupDifference>,
    last_result: u32,
    switched_at: chrono::DateTime<chrono::Local>,
    pub(super) pane: Option<(u64, u64)>,
    linked: Option<link::Destination>,
    reviewed_prompt: Option<w11term::events::PromptToken>,
    id: u64,
    task: Task,
    source: Option<TabId>,
    evidence: String,
    pub(super) turns: Vec<Turn>,
    draft: Option<Draft>,
}

struct Draft {
    alternates: Vec<source::Draft>,
    interrupted_reply: Option<streaming::InterruptedReply>,
    staged_output: Option<CapturedOutput>,
    input_edited: bool,
    staged_review: bool,
    question: String,
    attachment: Option<Attachment>,
    command: Option<command::Line>,
    edit_primary: bool,
    redaction: Option<redaction::Editor>,
}

impl Analysis {
    fn title(&self) -> String {
        // Never surface a private unsent question, command or capture in the list.
        let title = self
            .turns
            .first()
            .map(|t| t.question.as_str())
            .filter(|q| !q.is_empty())
            .unwrap_or_else(|| {
                self.task
                    .purpose()
                    .split(" · ")
                    .next()
                    .unwrap_or("Analysis")
            });
        approval_text_preview(title, 72)
    }

    fn details(&self) -> String {
        let mut label = self.switched_at.format("%Y-%m-%d %H:%M:%S %:z").to_string();
        if let Some(turn) = self.turns.last() {
            if let Some(model) = &turn.reply.model {
                label.push_str(&format!("  ·  {}", approval_text_preview(model, 80)));
            }
            if turn.reply.truncated {
                label.push_str("  ·  Incomplete");
            }
        }
        label.push_str(&format!(
            "  ·  Reopens with {}",
            self.destination.provider()
        ));
        if self.created_chat.is_some() {
            label.push_str("  ·  Open WebUI copy");
        }
        if let Some(draft) = &self.draft {
            label.push_str("  ·  Draft");
            if draft.interrupted_reply.is_some() {
                label.push_str("  ·  Interrupted reply");
            }
        }
        if let Some(cost) = billing::recorded_cost(self.turns.iter().map(|turn| &turn.reply)) {
            label.push_str("  ·  ");
            label.push_str(&cost);
        }
        match self.turns.len() {
            0 => (),
            1 => label.push_str("  ·  1 reply"),
            n => label.push_str(&format!("  ·  {n} replies")),
        }
        label
    }

    fn label(&self) -> String {
        format!("#{}  {}  ·  {}", self.id, self.title(), self.details())
    }
}

impl PageState {
    pub(super) fn keep_draft(&self) -> bool {
        self.input_edited
            || !self.question.is_empty()
            || self.attachment.is_some()
            || (self.task == Some(Task::Scratchpad) && self.scratchpad.has_results())
            || self.redaction_pending()
            || self
                .interrupted_reply
                .as_ref()
                .is_some_and(|reply| reply.keep_with_draft)
    }

    pub(super) fn switch_away(&mut self) {
        self.file_return = None;
        self.direct = direct::State::default();
        self.terminal_output = None;
        let alternates = self.take_edited_alternates();
        // An untouched capture may contain secrets. Retain it only when the
        // user worked on the draft or opted to keep it with an interrupted reply.
        let draft = self.keep_draft().then(|| {
            let mut redaction = self.redaction.take();
            if let Some(editor) = &mut redaction {
                // Keep unfinished replacements blocking review, never the pre-mask text.
                editor.clear_undo();
            }
            Draft {
                alternates,
                interrupted_reply: self.take_retained_reply(),
                staged_output: self.staged_output.take(),
                input_edited: std::mem::take(&mut self.input_edited),
                staged_review: std::mem::take(&mut self.staged_review),
                question: std::mem::take(&mut self.question),
                attachment: self.attachment.take(),
                command: self.command.take(),
                edit_primary: self.edit_primary,
                redaction,
            }
        });
        self.scratchpad.dismiss();
        let scratchpad = std::mem::take(&mut self.scratchpad);
        self.archive_with(draft, scratchpad);
        self.input_limit = Default::default();
        self.reply_limit = Default::default();
        self.saved_origin = None;
        self.report = Default::default();
        self.report_selection = None;
        self.report_table = None;
        self.report_bytes = None;
        self.health_history = Default::default();
        self.interval_source = None;
        self.memory_source = None;
        self.storage_source = None;
        self.inspection_review = None;
        self.process_key = None;
        self.syscall_source = None;
        self.timing_source = None;
        self.compared_logs = None;
        self.log_timeline = None;
        self.cpu_comparison = None;
        self.triage_changes = None;
        self.watch_source = None;
        self.packet_source = None;
        self.cpu_source = None;
        self.reader_slot.clear();
        self.log_source = None;
        self.output_source = None;
        self.scrollback = None;
        self.comparison = None;
        self.group_difference = None;
        self.last_result = 0;
        self.reviewed_prompt = None;
        self.linked = None;
        self.link_picker = None;
        self.recent_panel = None;
    }

    // Branches carry the draft forward and only archive the previous answers.
    pub(super) fn archive(&mut self) {
        self.archive_with(None, self.scratchpad.branch());
    }

    fn archive_with(&mut self, draft: Option<Draft>, scratchpad: scratchpad::State) {
        // Only an explicitly retained draft can carry interrupted output.
        // Branches, transcripts and requests use completed turns alone.
        self.interrupted_reply = None;
        self.find = None;
        self.link_commands = false;
        self.output_focus = None;
        self.process_focus = None;
        self.storage_focus = None;
        self.opinion = None;
        self.suggestion = None;
        self.picker = None;
        self.expanded.clear();
        self.detach();
        for turn in &mut self.turns {
            turn.formatted.take();
        }
        // A branch can omit part of the exported transcript. Only the
        // original conversation retains its server snapshot.
        let created_chat = self.created_chat.take();
        // Invalidate callbacks even when abandoning an untouched capture.
        self.sequence += 1;
        if self.turns.is_empty() && draft.is_none() {
            return;
        }
        self.recent.insert(
            0,
            Analysis {
                scratchpad,
                input_limit: self.input_limit,
                reply_limit: self.reply_limit,
                destination: provider::Destination::capture(self),
                saved_origin: self.saved_origin,
                created_chat,
                report: self.report.clone(),
                report_selection: self.report_selection,
                report_table: self.report_table.clone(),
                report_bytes: self.report_bytes,
                health_history: self.health_history.clone(),
                interval_source: self.interval_source.clone(),
                memory_source: self.memory_source.clone(),
                storage_source: self.storage_source.clone(),
                process_key: self.process_key.clone(),
                syscall_source: self.syscall_source.clone(),
                timing_source: self.timing_source.clone(),
                compared_logs: self.compared_logs.clone(),
                log_timeline: self.log_timeline.clone(),
                cpu_comparison: self.cpu_comparison.clone(),
                triage_changes: self.triage_changes.clone(),
                watch_source: self.watch_source.clone(),
                packet_source: self.packet_source.clone(),
                cpu_source: self.cpu_source.clone(),
                log_source: self.log_source,
                output_source: self.output_source.clone(),
                scrollback: self.scrollback,
                comparison: self.comparison.clone(),
                group_difference: self.group_difference,
                last_result: self.last_result,
                switched_at: chrono::Local::now(),
                pane: self.pane,
                linked: self.linked,
                reviewed_prompt: self.reviewed_prompt,
                id: self.sequence,
                task: self.task.unwrap_or(Task::Draft),
                source: self.source_tab,
                evidence: self.evidence.clone(),
                turns: std::mem::take(&mut self.turns),
                draft,
            },
        );
        self.recent.truncate(8);
    }

    pub(super) fn resume(&mut self, entry: u64) {
        let Some(index) = self.recent.iter().position(|item| item.id == entry) else {
            return;
        };
        let saved = self.recent.remove(index);
        self.switch_away();
        saved.destination.restore(self);
        self.scratchpad = saved.scratchpad;
        self.input_limit = saved.input_limit;
        self.reply_limit = saved.reply_limit;
        self.saved_origin = saved.saved_origin;
        self.created_chat = saved.created_chat;
        self.task = Some(saved.task);
        self.pane = saved.pane;
        self.linked = saved.linked;
        self.report = saved.report;
        self.report_selection = saved.report_selection;
        self.report_table = saved.report_table;
        self.report_bytes = saved.report_bytes;
        self.health_history = saved.health_history;
        self.interval_source = saved.interval_source;
        self.memory_source = saved.memory_source;
        self.storage_source = saved.storage_source;
        self.process_key = saved.process_key;
        self.syscall_source = saved.syscall_source;
        self.timing_source = saved.timing_source;
        self.compared_logs = saved.compared_logs;
        self.log_timeline = saved.log_timeline;
        self.cpu_comparison = saved.cpu_comparison;
        self.triage_changes = saved.triage_changes;
        self.watch_source = saved.watch_source;
        self.packet_source = saved.packet_source;
        self.cpu_source = saved.cpu_source;
        self.log_source = saved.log_source;
        self.output_source = saved.output_source;
        self.scrollback = saved.scrollback;
        self.comparison = saved.comparison;
        self.group_difference = saved.group_difference;
        self.last_result = saved.last_result;
        self.reviewed_prompt = saved.reviewed_prompt;
        self.source_tab = saved.source;
        self.evidence = saved.evidence;
        self.turns = saved.turns;
        if let Some(draft) = saved.draft {
            self.alternates = draft.alternates;
            self.interrupted_reply = draft.interrupted_reply;
            self.staged_output = draft.staged_output;
            self.input_edited = draft.input_edited;
            self.staged_review = draft.staged_review;
            self.question = draft.question;
            self.attachment = draft.attachment;
            self.command = draft.command;
            self.edit_primary = draft.edit_primary;
            self.redaction = draft.redaction;
            self.status = Some("Draft restored. Review before sending.".into());
        }
    }

    fn item(&self, entry: u64) -> Option<&Analysis> {
        self.recent.iter().find(|s| s.id == entry)
    }

    pub(super) fn recent_action(&mut self, ticket: Arc<()>, change: Change) {
        let Some(panel) = self.recent_panel.as_deref_mut() else {
            return;
        };
        if let Change::Filter(query) = change {
            if matches!(panel.detail, Detail::List) && Arc::ptr_eq(&panel.input, &ticket) {
                panel.filter(query, &self.recent);
            }
            return;
        }
        if !Arc::ptr_eq(&ticket, &panel.ticket) {
            return;
        }
        let item = |id| self.recent.iter().find(|entry| entry.id == id);
        let detail = match (&panel.detail, change) {
            (_, Change::Close) => {
                self.recent_panel = None;
                return;
            }
            (_, Change::List) => Detail::List,
            (Detail::List, Change::Resume(id)) if panel.visible(id) => return self.resume(id),
            (Detail::Preview(entry, ..) | Detail::Interrupted(entry, _), Change::Resume(id))
                if *entry == id =>
            {
                return self.resume(id);
            }
            (Detail::Interrupted(entry, _), Change::Step(false))
                if let Some(last) = item(*entry).and_then(|a| a.turns.len().checked_sub(1)) =>
            {
                Detail::Preview(*entry, last, Default::default())
            }
            (Detail::Preview(entry, index, _), Change::Step(later)) => {
                let Some(next) = (if later {
                    index.checked_add(1)
                } else {
                    index.checked_sub(1)
                }) else {
                    return;
                };
                let Some(analysis) = item(*entry) else {
                    return;
                };
                if next < analysis.turns.len() {
                    Detail::Preview(*entry, next, Default::default())
                } else if next == analysis.turns.len() && panel.interrupted(analysis).is_some() {
                    Detail::Interrupted(*entry, Default::default())
                } else {
                    return;
                }
            }
            (Detail::Preview(entry, index, _), Change::QuoteMatch(id)) if *entry == id => {
                let Some(range) = panel
                    .results
                    .get(&id)
                    .filter(|row| row.index == *index)
                    .and_then(|row| row.reply_match.clone())
                else {
                    return;
                };
                let index = *index;
                if self.quote_target().is_some()
                    && let Some(turn) = self.item(id).and_then(|item| item.turns.get(index))
                    && let Some(recent_reply) = passage::around(&turn.reply.text, range)
                {
                    self.stage_excerpt(Attachment::RecentReply { recent_reply });
                }
                return;
            }
            (Detail::Preview(entry, index, _), Change::Attach(id)) if *entry == id => {
                let index = *index;
                if self.quote_target().is_some()
                    && let Some(turn) = self.item(id).and_then(|item| item.turns.get(index))
                {
                    self.stage_excerpt(Attachment::RecentReply {
                        recent_reply: turn.reply.text.clone(),
                    });
                }
                return;
            }
            (Detail::List, Change::Preview(id))
                if panel.visible(id) && item(id).and_then(|a| panel.interrupted(a)).is_some() =>
            {
                Detail::Interrupted(id, Default::default())
            }
            (Detail::List, Change::Preview(id))
                if panel.visible(id)
                    && let Some(last) = item(id).and_then(|a| a.turns.len().checked_sub(1)) =>
            {
                let index = panel.results.get(&id).map_or(last, |found| found.index);
                Detail::Preview(id, index, Default::default())
            }
            (Detail::List, Change::Remove(target))
                if target.map_or(!panel.filtered(), |id| {
                    panel.visible(id) && item(id).is_some()
                }) =>
            {
                Detail::Remove(target)
            }
            (Detail::Remove(expected), Change::Confirm(target)) if *expected == target => {
                self.recent
                    .retain(|item| target.is_some_and(|id| item.id != id));
                if let Some(id) = target {
                    panel.results.remove(&id);
                }
                if self.recent.is_empty() {
                    self.recent_panel = None;
                    return;
                }
                Detail::List
            }
            _ => return,
        };
        panel.ticket = Arc::new(());
        panel.input = Arc::new(());
        panel.detail = detail;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(text: &str) -> Turn {
        Turn {
            output: None,
            question: "private question".into(),
            attachment: Some(Attachment::Command("private attachment".into())),
            reply: Reply {
                text: text.into(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        }
    }

    fn ticket(page: &PageState) -> Arc<()> {
        page.recent_panel.as_ref().unwrap().ticket.clone()
    }

    #[test]
    fn recent_costs_follow_recorded_providers_and_only_include_submitted_turns() {
        use openrouter::ledger::Provider;
        let priced = |provider, nanos| {
            let mut item = turn("private answer");
            item.reply.usage = Some(openrouter::Usage {
                provider: Some(provider),
                cost_usd_nanos: Some(nanos),
                ..Default::default()
            });
            item
        };
        let mut page = PageState::default();
        page.question = "draft".into();
        page.switch_away();
        let draft = page.recent[0].details();
        assert!(draft.contains("Draft"));
        assert!(!draft.contains("Unpriced"));
        assert!(!draft.contains('$'));

        page.turns = vec![
            priced(Provider::OpenRouter, 15_000_000),
            priced(Provider::OpenAI, 500_000),
            turn("legacy"),
        ];
        page.switch_away();
        let entry = page
            .recent
            .iter_mut()
            .find(|entry| entry.turns.len() == 3)
            .unwrap();
        assert!(
            entry
                .label()
                .contains("Charged $0.015 · Estimated $0.0005 · 1 unpriced")
        );
        entry.turns = vec![priced(Provider::OpenRouter, 0)];
        assert!(entry.details().contains("Charged $0.00"));
        entry.turns = vec![turn("legacy")];
        assert!(entry.details().contains("Unpriced"));
        assert!(!entry.details().contains('$'));
    }

    #[test]
    fn recent_search_only_uses_submitted_messages_and_never_changes_the_active_draft() {
        let mut page = PageState::default();
        page.evidence = "unsent initial evidence".into();
        page.input_edited = true;
        page.switch_away();
        page.evidence = "original [7]".into();
        page.turns = vec![turn("a result"), turn("another result")];
        page.attachment = Some(Attachment::Command("unsent attachment".into()));
        page.question = "unsent follow-up".into();
        page.switch_away();
        page.question = "active draft".into();
        let mut panel = Panel::default();
        for query in ["unsent", "active draft", ".*"] {
            panel.filter(query.into(), &page.recent);
            assert!(panel.results.is_empty() && panel.error.is_none());
        }
        for (query, snippet, index) in [
            ("[7]", "Original input · original [7]", 0),
            ("A ReSuLt", "Reply 1 · a result", 0),
            ("result", "Reply 2 · another result", 1),
            ("question", "Question 2 · private question", 1),
            ("attachment", "Attachment 2 · private attachment", 1),
        ] {
            panel.filter(query.into(), &page.recent);
            assert_eq!(panel.results.len(), 1);
            assert_eq!(panel.results[&2].snippet, snippet);
            assert_eq!(panel.results[&2].index, index);
        }
        panel.filter("x".repeat(1025), &page.recent);
        assert!(panel.error.is_some() && panel.results.is_empty());
        assert_eq!(page.question, "active draft");
    }

    #[test]
    fn recent_filter_invalidates_old_rows_and_survives_navigation_and_removal() {
        let mut page = PageState::default();
        page.turns.push(turn("other"));
        page.switch_away();
        page.turns = vec![turn("first"), turn("second")];
        page.switch_away();
        page.recent_panel = Some(Box::default());
        let input = page.recent_panel.as_ref().unwrap().input.clone();
        let old = ticket(&page);
        for query in ["f", "first"] {
            page.recent_action(input.clone(), Change::Filter(query.into()));
        }
        page.recent_action(old, Change::Preview(2));
        for action in [
            Change::Resume(1),
            Change::Remove(None),
            Change::Remove(Some(1)),
            Change::Preview(1),
        ] {
            page.recent_action(ticket(&page), action);
            assert!(matches!(
                page.recent_panel.as_ref().unwrap().detail,
                Detail::List
            ));
        }
        page.recent_action(ticket(&page), Change::Preview(2));
        assert!(matches!(
            page.recent_panel.as_ref().unwrap().detail,
            Detail::Preview(2, 0, _)
        ));
        page.recent_action(ticket(&page), Change::List);
        page.recent_action(input, Change::Filter("late".into()));
        page.recent_action(ticket(&page), Change::Remove(Some(2)));
        page.recent_action(ticket(&page), Change::Confirm(Some(2)));
        let panel = page.recent_panel.as_ref().unwrap();
        assert_eq!(panel.query, "first");
        assert!(panel.results.is_empty() && !panel.visible(1));
        page.recent_action(panel.input.clone(), Change::Filter(String::new()));
        assert!(page.recent_panel.as_ref().unwrap().visible(1));
        assert_eq!(page.recent.len(), 1);
    }

    #[test]
    fn recent_preview_reads_partial_markdown_without_exposing_it_as_a_turn() {
        let mut page = PageState::default();
        page.turns.push(turn("finished answer"));
        page.question = "private edits".into();
        let saved = streaming::tests::interrupt_and_go_back(&mut page);
        page.recover_reply(&saved, streaming::Recovery::KeepWithDraft(true));
        page.switch_away();
        let key = page.recent[0].id;
        assert!(!page.recent[0].label().contains("buffered"));
        page.turns.push(turn("active answer"));
        page.question = "current draft".into();
        page.recent_panel = Some(Box::default());

        let act = |p: &mut PageState, change| p.recent_action(ticket(p), change);
        let filter = |p: &mut PageState, text: &str| {
            let input = p.recent_panel.as_ref().unwrap().input.clone();
            p.recent_action(input, Change::Filter(text.into()));
        };
        filter(&mut page, "buffered");
        assert!(!page.recent_panel.as_ref().unwrap().visible(key));
        filter(&mut page, "finished answer");
        act(&mut page, Change::Preview(key));
        act(&mut page, Change::Step(true));
        assert!(matches!(
            page.recent_panel.as_ref().unwrap().detail,
            Detail::Preview(_, 0, _)
        ));

        act(&mut page, Change::List);
        filter(&mut page, "");
        act(&mut page, Change::Preview(key));
        assert!(matches!(
            page.recent_panel.as_ref().unwrap().detail,
            Detail::Interrupted(..)
        ));
        act(&mut page, Change::Step(false));
        assert!(matches!(
            page.recent_panel.as_ref().unwrap().detail,
            Detail::Preview(_, 0, _)
        ));
        let stale = ticket(&page);
        act(&mut page, Change::Step(true));
        page.recent_action(stale, Change::Attach(key));
        act(&mut page, Change::Attach(key));
        act(&mut page, Change::QuoteMatch(key));
        assert!(page.attachment.is_none() && page.pending.is_none());
        assert_eq!(page.question, "current draft");
        assert_eq!(page.turns[0].reply.text, "active answer");
        assert!(matches!(
            page.recent_panel.as_ref().unwrap().detail,
            Detail::Interrupted(..)
        ));
        act(&mut page, Change::Resume(key));
        assert_eq!(page.question, "private edits");
        assert!(page.interrupted_reply.is_some());
        assert_eq!(page.turns.len(), 1);
    }

    #[test]
    fn recent_passages_follow_the_open_reply_and_exclude_unmatched_or_unsent_text() {
        let mut page = PageState::default();
        let long = format!(
            "private-before {}\na\nb\nneedle[1] 雪\nc\nd\nprivate-after",
            "y".repeat(openrouter::MAX_INPUT)
        );
        page.turns = vec![turn(&long), turn("other answer")];
        page.question = "unsent question".into();
        page.switch_away();
        page.task = Some(Task::Viewport);
        page.evidence = "visible now".into();
        page.question = "Compare?".into();
        let mut panel = Panel::default();
        for query in ["private question", "private attachment", "other answer"] {
            panel.filter(query.into(), &page.recent);
            assert!(panel.results[&1].reply_match.is_none());
        }
        panel.filter("NEEDLE[1]".into(), &page.recent);
        page.recent_panel = Some(Box::new(panel));
        page.recent_action(ticket(&page), Change::Preview(1));
        let stale = ticket(&page);
        page.recent_action(ticket(&page), Change::Step(true));
        page.recent_action(ticket(&page), Change::QuoteMatch(1));
        assert!(page.attachment.is_none());
        page.recent_action(ticket(&page), Change::Step(false));
        page.recent_action(stale, Change::QuoteMatch(1));
        page.recent_action(ticket(&page), Change::QuoteMatch(2));
        assert!(page.attachment.is_none());
        page.attachment = Some(Attachment::Command("pending".into()));
        page.recent_action(ticket(&page), Change::QuoteMatch(1));
        assert_eq!(page.draft_text(), "pending");
        page.detach();
        page.recent_action(ticket(&page), Change::QuoteMatch(1));
        assert!(page.recent_panel.is_none());
        assert_eq!(
            page.draft_text(),
            "[Excerpt from lines 2–6]\r[Earlier text omitted]\ra\rb\rneedle[1] 雪\rc\rd\r[Later text omitted]"
        );
        assert_eq!(page.evidence, "visible now");
        assert_eq!(page.question, "Compare?");
        assert_eq!(page.recent[0].turns[0].reply.text, long);
    }

    #[test]
    fn a_quote_only_includes_the_visible_answer_and_never_replaces_a_staged_attachment() {
        let mut page = PageState::default();
        page.prefs.model = "original/router".into();
        page.turns = vec![turn("other reply"), turn("quoted\r\nreply")];
        page.question = "private draft".into();
        page.switch_away();
        let server: openrouter::webui::Server = serde_json::from_value(serde_json::json!({
            "name":"Lab", "address":"https://chat.example/", "revision": 1
        }))
        .unwrap();
        page.use_server(openrouter::webui::Profile {
            server: server.clone(),
            preferred: Some("local:latest".into()),
        });
        page.turns.push(turn("active reply"));
        page.question = "current question".into();
        page.pane = Some((4, 6));
        page.recent_panel = Some(Box::default());
        let list = ticket(&page);
        page.recent_action(list.clone(), Change::Preview(1));
        let view = ticket(&page);
        page.recent_action(list, Change::Attach(1));
        page.recent_action(view.clone(), Change::Attach(2));
        assert!(page.attachment.is_none());
        page.recent_action(view.clone(), Change::Step(true));
        assert!(Arc::ptr_eq(&view, &ticket(&page)));
        page.recent_action(view.clone(), Change::Step(false));
        let first = ticket(&page);
        page.recent_action(view, Change::Attach(1));
        assert!(page.attachment.is_none());
        page.recent_action(first.clone(), Change::Step(false));
        assert!(Arc::ptr_eq(&first, &ticket(&page)));
        page.recent_action(first, Change::Attach(1));
        assert_eq!(page.draft_text(), "other reply");
        page.detach();
        page.recent_panel = Some(Box::default());
        page.recent_action(ticket(&page), Change::Preview(1));
        page.recent_action(ticket(&page), Change::Step(false));
        page.recent_action(ticket(&page), Change::Step(true));
        let view = ticket(&page);
        page.attachment = Some(Attachment::Command("already staged".into()));
        page.recent_action(view.clone(), Change::Attach(1));
        assert_eq!(page.draft_text(), "already staged");
        page.detach();
        page.recent_action(view, Change::Attach(1));
        assert!(page.recent_panel.is_none() && page.bound_to(4, 6));
        assert_eq!(page.turns[0].reply.text, "active reply");
        assert_eq!(page.question, "current question");
        assert_eq!(page.draft_text(), "quoted\rreply");
        assert_eq!(page.server(), Some(&server));
        assert_eq!(page.selected_model(), "local:latest");
        assert_eq!(
            page.recent[0].draft.as_ref().unwrap().question,
            "private draft"
        );
    }

    #[test]
    fn only_the_current_confirmation_can_remove_the_requested_entry() {
        let mut page = PageState::default();
        for question in ["first", "second"] {
            page.question = question.into();
            page.switch_away();
        }
        page.question = "current".into();
        page.recent_panel = Some(Box::default());
        let list = ticket(&page);
        page.recent_action(list.clone(), Change::Preview(1));
        assert!(Arc::ptr_eq(&list, &ticket(&page)), "no reply to preview");
        page.recent_action(list.clone(), Change::Remove(Some(1)));
        let confirm = ticket(&page);
        page.recent_action(list, Change::Confirm(Some(1)));
        page.recent_action(confirm.clone(), Change::Confirm(None));
        page.recent_action(confirm.clone(), Change::Confirm(Some(2)));
        assert_eq!(page.recent.len(), 2);
        page.recent_action(confirm, Change::Confirm(Some(1)));
        assert_eq!(page.recent.len(), 1);
        assert_eq!(page.recent[0].id, 2);
        page.recent_action(ticket(&page), Change::Remove(None));
        page.recent_action(ticket(&page), Change::Confirm(None));
        assert!(page.recent.is_empty() && page.recent_panel.is_none());
        assert_eq!(page.question, "current");
    }

    #[test]
    fn switching_keeps_edits_and_unfinished_redactions_but_drops_untouched_captures() {
        let mut page = PageState::default();
        page.task = Some(Task::Viewport);
        page.set_evidence(Ok("private original".into()));
        page.command = Some(command::Line::Omitted(Zeroizing::new(
            "private command".into(),
        )));
        page.switch_away();
        assert!(page.recent.is_empty() && page.command.is_none());

        page.redact(redaction::Edit::Toggle);
        page.redact(redaction::Edit::Find("private".into()));
        page.redact(redaction::Edit::Apply);
        page.change_reply_limit(openrouter::ReplyLimit::CHOICES[2]);
        page.switch_away();
        assert_eq!(page.reply_limit, openrouter::ReplyLimit::default());
        let id = page.recent[0].id;
        assert!(page.recent[0].label().contains("Draft"));
        assert!(!page.recent[0].label().contains("original"));
        page.set_evidence(Ok("different".into()));
        page.resume(id);
        assert_eq!(page.reply_limit, openrouter::ReplyLimit::CHOICES[2]);
        page.redact(redaction::Edit::Undo);
        assert_eq!(page.evidence, "[redacted] original");
        page.redact(redaction::Edit::Find("original".into()));
        page.switch_away();
        assert!(!page.redaction_pending());
        page.resume(page.recent[0].id);
        assert!(page.redaction_pending());
        page.redact(redaction::Edit::Apply);
        assert_eq!(page.evidence, "[redacted] [redacted]");
    }

    #[test]
    fn the_eight_entry_limit_applies_to_drafts_and_stale_ids_cannot_replace_work() {
        let mut page = PageState::default();
        for n in 1..=9 {
            page.question = format!("private question {n}");
            page.switch_away();
        }
        assert_eq!(page.recent.len(), 8);
        assert!(
            page.recent
                .iter()
                .all(|item| !item.label().contains("private"))
        );
        page.question = "current".into();
        page.resume(1);
        assert_eq!(page.question, "current");
        page.resume(2);
        assert_eq!(page.question, "private question 2");
        assert_eq!(page.recent.len(), 8);
        page.resume(page.recent[0].id);
        assert_eq!(page.question, "current");
    }
}
