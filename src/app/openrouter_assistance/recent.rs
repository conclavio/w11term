//! Volatile, tab-local history. Persistent copies and exports use completed() only.
use super::*;

pub(super) struct Analysis {
    pub(super) pane: Option<(u64, u64)>,
    id: u64,
    task: Task,
    source: Option<TabId>,
    evidence: String,
    pub(super) turns: Vec<Turn>,
    draft: Option<Draft>,
}

struct Draft {
    input_edited: bool,
    question: String,
    attachment: Option<Attachment>,
    command: Option<Zeroizing<String>>,
    redaction: Option<redaction::Editor>,
}

impl Analysis {
    fn label(&self) -> String {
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
        let mut label = format!("#{}  {}", self.id, approval_text_preview(title, 72));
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
}

impl PageState {
    pub(super) fn switch_away(&mut self) {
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
                input_edited: std::mem::take(&mut self.input_edited),
                question: std::mem::take(&mut self.question),
                attachment: self.attachment.take(),
                command: self.command.take(),
                redaction,
            }
        });
        self.archive_with(draft);
        self.show_history = false;
    }

    // Branches carry the draft forward and only archive the previous answers.
    pub(super) fn archive(&mut self) {
        self.archive_with(None);
    }

    fn archive_with(&mut self, draft: Option<Draft>) {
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
                pane: self.pane,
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
        self.source_tab = saved.source;
        self.evidence = saved.evidence;
        self.turns = saved.turns;
        if let Some(draft) = saved.draft {
            self.input_edited = draft.input_edited;
            self.question = draft.question;
            self.attachment = draft.attachment;
            self.command = draft.command;
            self.redaction = draft.redaction;
            self.status = Some("Draft restored. Review before sending.".into());
        }
    }

    pub(super) fn history_fields(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
        fields: &mut Vec<KeyedView>,
    ) {
        if !self.show_history {
            return;
        }
        fields.push(line("history-note","Up to eight conversations and edited drafts stay in this tab until you close it. Switching requires a fresh review."));
        for saved in &self.recent {
            let entry = saved.id;
            fields.push(KeyedView::new(
                format!("history-{entry}"),
                Button::new()
                    .is_enabled(idle)
                    .on_click(ctx.callback(move |_| message(Action::Resume(id, entry))))
                    .content(saved.label()),
            ));
        }
        fields.push(KeyedView::new(
            "clear",
            panel_button(id, ctx)("Clear recent analyses", idle, Action::ClearHistory),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_keeps_edits_and_unfinished_redactions_but_drops_untouched_captures() {
        let mut page = PageState::default();
        page.task = Some(Task::Viewport);
        page.set_evidence(Ok("private original".into()));
        page.command = Some(Zeroizing::new("private command".into()));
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
