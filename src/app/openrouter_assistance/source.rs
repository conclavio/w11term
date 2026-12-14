//! Two local previews for one initial question. Only the selected one enters
//! a review, a completed conversation, or a saved/exported transcript.
use super::*;

pub(super) struct Draft {
    task: Task,
    evidence: String,
    edited: bool,
    command: Option<Zeroizing<String>>,
    output: Option<output::Source>,
}

pub(super) fn command_line(entry: &wezterm_term::CompletedCommand) -> Option<Zeroizing<String>> {
    entry
        .command
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|s| Zeroizing::new(display_safe(s)))
}

impl TerminalApp {
    pub(super) fn switch_analysis_source(
        &mut self,
        id: TabId,
        sequence: u64,
        task: Task,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(id) {
            return;
        }
        let Some(page) = self
            .openrouter_page(id)
            .filter(|p| p.can_switch_source(sequence, task))
        else {
            return;
        };
        page.review = None;
        page.status = None;
        // Switching back is local, even if the original session has since ended.
        // Never silently replace a preview the user has seen or redacted.
        if let Some(draft) = page.alternate.take() {
            page.exchange_preview(draft);
            return;
        }
        let Some((pane, generation)) = page.pane else {
            return;
        };
        let source = self.analysis_source(pane, generation);
        let Some(page) = self.openrouter_page(id) else {
            return;
        };
        let Some((_, frame)) = source else {
            page.status = Some(
                "The original pane closed, reconnected or is busy. Your preview is unchanged."
                    .into(),
            );
            return;
        };
        if task == Task::Viewport {
            let (ticket, _) = page.begin("Preparing visible terminal text…", false);
            run(ctx, id, ticket, move |_| {
                Ok(Outcome::SourceViewport(Evidence::Viewport(frame).read()))
            });
        } else if let Some(entry) = frame.command_history.back()
            && let Some(excerpt) = command_history::analysis_excerpt(entry, None)
        {
            let evidence = page.prepare_text(&excerpt.text);
            page.exchange_preview(Box::new(Draft {
                task,
                evidence,
                edited: false,
                command: command_line(entry),
                output: Some(output::Source::new(entry.id, excerpt.offsets)),
            }));
        } else {
            page.status = Some("No completed command is available. Enable OSC 133 shell integration and run a command in the original pane.".into());
        }
    }
}

impl PageState {
    fn initial_source(&self) -> Option<Task> {
        self.pane?;
        // History pages may refer to older commands or a filtered subset.
        if !self.turns.is_empty() || self.attachment.is_some() || self.source_tab.is_some() {
            return None;
        }
        self.task
            .filter(|task| matches!(task, Task::Viewport | Task::CommandOutput))
    }

    fn can_switch_source(&self, sequence: u64, task: Task) -> bool {
        self.loaded
            && self.sequence == sequence
            && self.conversation_visible()
            && self.redaction.is_none()
            && matches!(
                (self.initial_source(), task),
                (Some(Task::Viewport), Task::CommandOutput)
                    | (Some(Task::CommandOutput), Task::Viewport)
            )
    }

    fn exchange_preview(&mut self, mut draft: Box<Draft>) {
        // Retire queued edits and the original TextBox's native undo history.
        self.sequence += 1;
        self.review = None;
        self.redaction = None;
        self.expanded.clear();
        std::mem::swap(&mut self.evidence, &mut draft.evidence);
        std::mem::swap(&mut self.command, &mut draft.command);
        std::mem::swap(&mut self.output_source, &mut draft.output);
        std::mem::swap(&mut self.input_edited, &mut draft.edited);
        draft.task = self
            .task
            .replace(draft.task)
            .expect("initial terminal source");
        self.alternate = Some(draft);
    }

    pub(super) fn receive_viewport(&mut self, capture: Result<String, &'static str>) {
        let text = match capture {
            Ok(text) if !text.trim().is_empty() => text,
            Ok(_) => {
                self.status =
                    Some("The visible pane contains no text. Your preview is unchanged.".into());
                return;
            }
            Err(error) => {
                self.status = Some(error.into());
                return;
            }
        };
        let evidence = self.prepare_text(&text);
        self.exchange_preview(Box::new(Draft {
            task: Task::Viewport,
            evidence,
            edited: false,
            command: None,
            output: None,
        }));
    }

    pub(super) fn take_edited_alternate(&mut self) -> Option<Box<Draft>> {
        let alternate = self.alternate.take().filter(|d| d.edited)?;
        if self.input_edited || !self.question.is_empty() || self.redaction_pending() {
            return Some(alternate);
        }
        // Only the other side was edited. Archive that draft alone rather
        // than retaining an untouched capture that could contain secrets.
        self.exchange_preview(alternate);
        self.alternate = None;
        None
    }

    pub(super) fn source_picker(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
    ) -> Option<KeyedView> {
        let source = self.initial_source()?;
        let sequence = self.sequence;
        let tab = |column, task, name: &'static str| {
            let active = task == source;
            Grid::new().grid_column(column).children((
                Button::new()
                    .automation_name(name)
                    .style(if active {
                        ButtonStyle::Default
                    } else {
                        ButtonStyle::Subtle
                    })
                    .is_enabled(idle && self.redaction.is_none())
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .on_click(
                        ctx.callback(move |_| message(Action::SwitchSource(id, sequence, task))),
                    )
                    .content(name),
                if active {
                    Border::new()
                        .height(3.0)
                        .width(22.0)
                        .corner_radius(1.5)
                        .vertical_alignment(VerticalAlignment::Bottom)
                        .background(Color::rgb(137, 195, 240))
                        .into()
                } else {
                    View::empty()
                },
            ))
        };
        Some(KeyedView::new(
            "source-picker",
            Border::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .corner_radius(6.0)
                .background(Color::rgb(29, 31, 35))
                .padding(2.0)
                .content(
                    Grid::new()
                        .columns([GridLength::Auto, GridLength::Auto])
                        .children((
                            tab(0, Task::Viewport, "Visible pane"),
                            tab(1, Task::CommandOutput, "Last command output"),
                        )),
                ),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command() -> PageState {
        let mut page = PageState::default();
        page.loaded = true;
        page.pane = Some((18, 22));
        page.task = Some(Task::CommandOutput);
        page.output_source = Some(output::Source::new(7, Default::default()));
        page.command = Some(Zeroizing::new("private command".into()));
        page.evidence = "edited [redacted]".into();
        page.input_edited = true;
        page
    }

    #[test]
    fn switching_preserves_per_source_edits_and_shares_only_the_question() {
        let mut page = command();
        page.question = "Which warning matters?".into();
        page.prefs.model = "fixture/model".into();
        page.review = Some(
            Review::prepare(
                Task::CommandOutput,
                page.prefs.clone(),
                page.evidence.clone(),
            )
            .unwrap(),
        );
        let initial = page.sequence;
        assert!(page.can_switch_source(initial, Task::Viewport));
        page.receive_viewport(Ok("private viewport\r\nnext row".into()));
        assert_eq!(page.evidence, "private viewport\rnext row");
        assert!(
            page.review.is_none()
                && !page.input_edited
                && page.command.is_none()
                && page.output_source.is_none()
        );
        assert!(!page.can_switch_source(initial, Task::CommandOutput));
        assert!(page.can_switch_source(page.sequence, Task::CommandOutput));
        page.redact(redaction::Edit::Toggle);
        page.redact(redaction::Edit::Find("private".into()));
        assert!(!page.can_switch_source(page.sequence, Task::CommandOutput));
        page.redact(redaction::Edit::Apply);
        page.redact(redaction::Edit::Toggle);
        page.switch_away();
        let id = page.sequence;
        page.resume(id);
        assert_eq!(page.evidence, "[redacted] viewport\rnext row");
        let other = page.alternate.take().unwrap();
        page.exchange_preview(other);
        assert_eq!(page.evidence, "edited [redacted]");
        assert!(page.task == Some(Task::CommandOutput) && page.output_source.is_some());
        assert_eq!(page.command.as_ref().unwrap().as_str(), "private command");
        assert_eq!(page.question, "Which warning matters?");
    }

    #[test]
    fn only_edited_sources_survive_in_recent_drafts() {
        let mut page = command();
        page.receive_viewport(Ok("untouched screen".into()));
        page.switch_away();
        page.resume(page.sequence);
        assert_eq!(page.evidence, "edited [redacted]");
        assert!(page.task == Some(Task::CommandOutput) && page.alternate.is_none());
        page.input_edited = false;
        page.receive_viewport(Ok("another untouched screen".into()));
        page.switch_away();
        assert!(page.recent.is_empty() && page.alternate.is_none());
    }

    #[test]
    fn a_failed_or_stale_capture_cannot_replace_the_input() {
        let mut page = command();
        let (ticket, _) = page.begin("capturing", false);
        assert!(!page.can_switch_source(page.sequence, Task::Viewport));
        page.finish(
            Arc::new(()),
            Ok(Outcome::SourceViewport(Ok("stale".into()))),
        );
        assert!(page.pending.is_some());
        page.finish(ticket, Ok(Outcome::SourceViewport(Err("no text"))));
        assert_eq!(page.status.as_deref(), Some("no text"));
        assert_eq!(page.evidence, "edited [redacted]");
        assert!(page.alternate.is_none() && page.command.is_some());
        page.source_tab = Some(23);
        assert!(page.initial_source().is_none());
        page.source_tab = None;
        page.pane = None;
        assert!(page.initial_source().is_none());
    }

    #[test]
    fn an_answer_discards_the_inactive_preview_and_closes_the_picker() {
        let mut page = command();
        page.receive_viewport(Ok("approved".into()));
        let (ticket, _) = page.begin("waiting", false);
        page.finish(
            ticket,
            Ok(Outcome::Reply(Reply {
                text: "answer".into(),
                model: None,
                usage: None,
                truncated: false,
            })),
        );
        assert!(page.alternate.is_none() && page.initial_source().is_none());
        assert_eq!(page.evidence, "approved");
        assert!(page.turns[0].attachment.is_none());
    }
}
