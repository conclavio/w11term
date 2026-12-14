//! Volatile, tab-local history. Persistent copies and exports use completed() only.
use super::*;

mod view;

#[derive(Default)]
pub(super) struct Panel {
    ticket: Arc<()>,
    detail: Detail,
}

#[derive(Default)]
enum Detail {
    #[default]
    List,
    Preview(u64, usize, std::cell::OnceCell<View>),
    Remove(Option<u64>),
}

#[derive(Clone, Copy)]
pub enum Change {
    Close,
    List,
    Resume(u64),
    Preview(u64),
    Step(bool),
    Attach(u64),
    Remove(Option<u64>),
    Confirm(Option<u64>),
}

pub(super) struct Analysis {
    report: std::sync::Weak<TriageReport>,
    log_source: Option<u64>,
    output_source: Option<output::Source>,
    comparison: Option<Arc<output::Comparison>>,
    last_result: u32,
    switched_at: chrono::DateTime<chrono::Local>,
    pub(super) pane: Option<(u64, u64)>,
    linked: Option<(u64, u64)>,
    reviewed_prompt: Option<w11term::events::PromptToken>,
    id: u64,
    task: Task,
    source: Option<TabId>,
    evidence: String,
    pub(super) turns: Vec<Turn>,
    draft: Option<Draft>,
}

struct Draft {
    alternate: Option<Box<source::Draft>>,
    staged_output: Option<output::Source>,
    input_edited: bool,
    staged_review: bool,
    question: String,
    attachment: Option<Attachment>,
    command: Option<command::Line>,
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
        if self.draft.is_some() {
            label.push_str("  ·  Draft");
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
    pub(super) fn switch_away(&mut self) {
        let alternate = self.take_edited_alternate();
        // Untouched captures can contain secrets. Only retain an initial
        // request when the user has worked on it.
        let draft = (self.input_edited
            || !self.question.is_empty()
            || self.attachment.is_some()
            || self.redaction_pending())
        .then(|| {
            let mut redaction = self.redaction.take();
            if let Some(editor) = &mut redaction {
                // Keep unfinished replacements blocking review, never the pre-mask text.
                editor.clear_undo();
            }
            Draft {
                alternate,
                staged_output: self.staged_output.take(),
                input_edited: std::mem::take(&mut self.input_edited),
                staged_review: std::mem::take(&mut self.staged_review),
                question: std::mem::take(&mut self.question),
                attachment: self.attachment.take(),
                command: self.command.take(),
                redaction,
            }
        });
        self.archive_with(draft);
        self.report = Default::default();
        self.log_source = None;
        self.output_source = None;
        self.comparison = None;
        self.last_result = 0;
        self.reviewed_prompt = None;
        self.linked = None;
        self.link_picker = None;
        self.recent_panel = None;
    }

    // Branches carry the draft forward and only archive the previous answers.
    pub(super) fn archive(&mut self) {
        self.archive_with(None);
    }

    fn archive_with(&mut self, draft: Option<Draft>) {
        self.find = None;
        self.link_commands = false;
        self.output_focus = None;
        self.opinion = None;
        self.suggestion = None;
        self.picker = None;
        self.expanded.clear();
        self.detach();
        for turn in &mut self.turns {
            turn.formatted.take();
        }
        // Invalidate callbacks even when abandoning an untouched capture.
        self.sequence += 1;
        if self.turns.is_empty() && draft.is_none() {
            return;
        }
        self.recent.insert(
            0,
            Analysis {
                report: self.report.clone(),
                log_source: self.log_source,
                output_source: self.output_source.clone(),
                comparison: self.comparison.clone(),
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
        self.task = Some(saved.task);
        self.pane = saved.pane;
        self.linked = saved.linked;
        self.report = saved.report;
        self.log_source = saved.log_source;
        self.output_source = saved.output_source;
        self.comparison = saved.comparison;
        self.last_result = saved.last_result;
        self.reviewed_prompt = saved.reviewed_prompt;
        self.source_tab = saved.source;
        self.evidence = saved.evidence;
        self.turns = saved.turns;
        if let Some(draft) = saved.draft {
            self.alternate = draft.alternate;
            self.staged_output = draft.staged_output;
            self.input_edited = draft.input_edited;
            self.staged_review = draft.staged_review;
            self.question = draft.question;
            self.attachment = draft.attachment;
            self.command = draft.command;
            self.redaction = draft.redaction;
            self.status = Some("Draft restored. Review before sending.".into());
        }
    }

    fn item(&self, entry: u64) -> Option<&Analysis> {
        self.recent.iter().find(|s| s.id == entry)
    }

    pub(super) fn recent_action(&mut self, ticket: Arc<()>, change: Change) {
        let Some(panel) = self
            .recent_panel
            .as_deref()
            .filter(|panel| Arc::ptr_eq(&ticket, &panel.ticket))
        else {
            return;
        };
        let detail = match (&panel.detail, change) {
            (_, Change::Close) => {
                self.recent_panel = None;
                return;
            }
            (_, Change::List) => Detail::List,
            (Detail::List, Change::Resume(id)) => return self.resume(id),
            (Detail::Preview(entry, ..), Change::Resume(id)) if *entry == id => {
                return self.resume(id);
            }
            (Detail::Preview(entry, index, _), Change::Step(later)) => {
                let Some(next) = (if later {
                    index.checked_add(1)
                } else {
                    index.checked_sub(1)
                }) else {
                    return;
                };
                if self
                    .item(*entry)
                    .and_then(|item| item.turns.get(next))
                    .is_none()
                {
                    return;
                }
                Detail::Preview(*entry, next, Default::default())
            }
            (Detail::Preview(entry, index, _), Change::Attach(id))
                if *entry == id && self.can_attach() =>
            {
                if let Some(turn) = self.item(id).and_then(|item| item.turns.get(*index)) {
                    self.stage_excerpt(Attachment::RecentReply {
                        recent_reply: turn.reply.text.clone(),
                    });
                }
                return;
            }
            (Detail::List, Change::Preview(id))
                if let Some(last) = self.item(id).and_then(|a| a.turns.len().checked_sub(1)) =>
            {
                Detail::Preview(id, last, Default::default())
            }
            (Detail::List, Change::Remove(target))
                if target.is_none_or(|id| self.item(id).is_some()) =>
            {
                Detail::Remove(target)
            }
            (Detail::Remove(expected), Change::Confirm(target)) if *expected == target => {
                self.recent
                    .retain(|item| target.is_some_and(|id| item.id != id));
                if self.recent.is_empty() {
                    self.recent_panel = None;
                    return;
                }
                Detail::List
            }
            _ => return,
        };
        self.recent_panel = Some(Box::new(Panel {
            detail,
            ..Panel::default()
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quote_only_includes_the_visible_answer_and_never_replaces_a_staged_attachment() {
        let mut page = PageState::default();
        let ticket = |page: &PageState| page.recent_panel.as_ref().unwrap().ticket.clone();
        let turn = |text: &str| Turn {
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
        };
        page.turns = vec![turn("other reply"), turn("quoted\r\nreply")];
        page.question = "private draft".into();
        page.switch_away();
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
        let ticket = |page: &PageState| page.recent_panel.as_ref().unwrap().ticket.clone();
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
        page.switch_away();
        let id = page.recent[0].id;
        assert!(page.recent[0].label().contains("Draft"));
        assert!(!page.recent[0].label().contains("original"));
        page.set_evidence(Ok("different".into()));
        page.resume(id);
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
