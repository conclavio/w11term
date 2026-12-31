//! A diagnostic file enters the same review and Find workflow as a remote
//! snapshot, without constructing a server, credentials or a process row.
use super::*;

impl Preview {
    pub(super) fn command<'a>(&self, rows: &'a [Process]) -> Option<&'a str> {
        match self.index {
            Some(index) => Some(&rows.get(index)?.command),
            None => Some(""),
        }
    }
}

impl Panel {
    pub(super) fn is_local(&self) -> bool {
        self.preview.as_ref().is_some_and(|p| p.index.is_none())
    }
}

impl PageState {
    pub(in crate::app::openrouter_assistance) fn can_open_diagnostic_text(&self) -> bool {
        self.loaded
            && self.conversation_visible()
            && !self.needs_provider
            && !self.direct.editing()
            && !self.redaction_pending()
            && self.attachment.is_none()
    }

    pub(in crate::app::openrouter_assistance) fn diagnostic_text_button(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let label = "Open diagnostic text…";
        let sequence = self.sequence;
        let turns = self.turns.len();
        title_tools::button(label)
            .is_enabled(self.can_open_diagnostic_text())
            .on_click(ctx.callback(move |_| {
                message(Action::OpenDiagnosticText(id, Pick::First(sequence, turns)))
            }))
            .content(FontIcon::new().glyph("\u{e8e5}"))
            .tooltip_with(title_tools::below(if self.attachment.is_some() {
                "Remove the current attachment before opening diagnostic text."
            } else {
                "Open a local UTF-8 log or text file for review (up to 4 MiB)"
            }))
    }

    // A fresh Files capture has no terminal, model reply or command to attach to.
    // Run after both initial provider setup and reuse of a loaded analysis tab.
    pub(in crate::app::openrouter_assistance) fn preview_captured_text(&mut self) {
        if self.task == Some(Task::LocalText)
            && !self.evidence.is_empty()
            && self.can_open_diagnostic_text()
        {
            let text = std::mem::take(&mut self.evidence);
            self.preview_diagnostic_text(text);
        }
    }

    pub(in crate::app::openrouter_assistance) fn preview_diagnostic_text(&mut self, text: String) {
        if !self.can_open_diagnostic_text() {
            return;
        }
        self.review = None;
        self.terminal_output = Some(Box::new(Panel {
            preview: Some(Preview {
                index: None,
                status: "Local UTF-8 text · The file name and path stay local.".into(),
                running: false,
                truncated: false,
                text,
                original: [0; 32],
                earlier: false,
                include_command: false,
            }),
            ..Default::default()
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sftp_text_targets_the_same_session_and_question_and_requires_an_empty_slot() {
        let mut page = PageState::default();
        page.loaded = true;
        page.task = Some(Task::LocalText);
        page.evidence = "original".into();
        page.question = "What changed?".into();
        let origin = Some((5, 7));
        let first = page.file_question(10, origin).unwrap();
        assert_eq!(first.file_action(), "Add to first question…");
        assert_eq!(page.file_question(10, None), Some(first));
        page.pane = origin;
        assert!(page.file_question(10, None).is_none());
        assert_eq!(page.file_question(10, origin), Some(first));
        assert!(page.file_question(10, Some((5, 8))).is_none());
        assert!(page.file_question(10, Some((6, 7))).is_none());
        page.pane = None;
        page.linked = origin.map(link::Destination::Ssh);
        assert!(page.file_question(10, None).is_none());
        assert!(page.file_question(10, Some((5, 8))).is_none());
        page.sequence += 1;
        assert_ne!(page.file_question(10, origin), Some(first));
        page.turns.push(Turn {
            output: None,
            question: "original".into(),
            attachment: None,
            reply: Reply {
                text: "check the log".into(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        });
        let next = page.file_question(10, origin).unwrap();
        assert_eq!(next.file_action(), "Add to follow-up…");
        page.preview_diagnostic_text("second".into());
        assert!(page.file_question(10, origin).is_none());
        page.stage_terminal_output("edited".into());
        assert!(matches!(
            page.attachment,
            Some(Attachment::LocalText { .. })
        ));
        assert!(page.file_question(10, origin).is_none());
        assert_eq!(page.evidence, "original");
        assert_eq!(page.question, "What changed?");
        assert_eq!(page.turns.len(), 1);
        assert_eq!(page.terminal(), origin);
    }

    #[test]
    fn captured_files_wait_for_settings_and_only_open_an_editable_copy() {
        let mut page = PageState::default();
        page.task = Some(Task::LocalText);
        page.set_evidence(Ok("log\n\u{202e}event".into()));
        page.preview_captured_text();
        assert!(page.terminal_output.is_none());
        page.loaded = true;
        page.needs_provider = true;
        page.preview_captured_text();
        assert!(page.terminal_output.is_none());
        page.needs_provider = false;
        page.preview_captured_text();
        let panel = page.terminal_output.as_ref().unwrap();
        assert_eq!(panel.preview.as_ref().unwrap().text, "log\r\\u{202e}event");
        assert!(panel.is_local() && panel.connection.is_none());
        assert!(page.evidence.is_empty() && page.review.is_none() && page.pane.is_none());
    }

    #[test]
    fn local_files_have_no_command_or_refresh_and_can_be_trimmed_before_staging() {
        let mut page = PageState::default();
        page.loaded = true;
        page.input_limit = openrouter::InputLimit::CHOICES[0];
        page.preview_diagnostic_text(format!(
            "private{}\rdiagnosis",
            "x".repeat(page.input_limit.bytes())
        ));
        let panel = page.terminal_output.as_ref().unwrap();
        assert!(panel.is_local() && panel.connection.is_none());
        assert_eq!(
            panel.requested_index(Edit::Refresh(panel.browser.revision)),
            None
        );
        let preview = panel.preview.as_ref().unwrap();
        let plan = preview.plan("unrelated", page.input_limit);
        assert!(plan.selected(false).is_none());
        let tail = plan.selected(true).unwrap();
        assert!(tail.contains("earlier output omitted to fit") && tail.ends_with("diagnosis"));
        assert!(!tail.contains("private") && !tail.contains("unrelated"));
        page.stage_terminal_output(tail.into());
        assert!(page.task == Some(Task::LocalText));
        assert!(page.review.is_none() && page.terminal_output.is_none());
        assert!(page.evidence.starts_with("Local diagnostic text"));
    }

    #[test]
    fn cancelled_and_retired_picks_leave_the_question_and_primary_capture_alone() {
        let mut page = PageState::default();
        page.loaded = true;
        page.task = Some(Task::Viewport);
        page.evidence = "pane".into();
        page.question = "Compare?".into();
        let (ticket, _) = page.begin("Choosing", false);
        let target = Pick::First(page.sequence, 0);
        page.finish(
            ticket.clone(),
            Ok(Outcome::DiagnosticText(target.clone(), None)),
        );
        page.finish(
            ticket,
            Ok(Outcome::DiagnosticText(target, Some("late".into()))),
        );
        assert!(page.terminal_output.is_none());
        page.preview_diagnostic_text("first\rsecret\rlast".into());
        let panel = page.terminal_output.as_mut().unwrap();
        panel.open_search();
        panel.search_edit(Edit::Query("last".into()), page.input_limit);
        panel.search_edit(Edit::Mode(panel.staging.clone(), 1), page.input_limit);
        let text = panel
            .search_edit(Edit::Use(panel.staging.clone()), page.input_limit)
            .unwrap();
        assert!(text.contains("3: last") && !text.contains("secret"));
        page.stage_terminal_output(text);
        assert_eq!(page.evidence, "pane");
        assert_eq!(page.question, "Compare?");
        assert!(matches!(
            page.attachment,
            Some(Attachment::LocalText { .. })
        ));
        assert!(!page.can_open_diagnostic_text());
        page.remove_attachment(page.sequence);
        assert!(page.can_open_diagnostic_text());
    }
}
