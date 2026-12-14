//! Two local previews for one initial question. Only the selected one enters
//! a review, a completed conversation, or a saved/exported transcript.
use super::*;

#[derive(Clone, Copy)]
pub enum Request {
    Switch(Task),
    Refresh { replace_edits: bool },
}

pub(super) struct Draft {
    task: Task,
    evidence: String,
    edited: bool,
    command: Option<command::Line>,
    output: Option<output::Source>,
}

impl TerminalApp {
    pub(super) fn change_analysis_source(
        &mut self,
        id: TabId,
        sequence: u64,
        request: Request,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(id) {
            return;
        }
        let Some(page) = self.openrouter_page(id) else {
            return;
        };
        let Some(task) = page.requested_source(sequence, request) else {
            return;
        };
        page.review = None;
        page.status = None;
        // Switching back is local, even if the original session has since ended.
        // Never silently replace a preview the user has seen or redacted.
        if matches!(request, Request::Switch(_))
            && let Some(draft) = page.alternate.take()
        {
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
                command: command::Line::from_capture(entry),
                output: Some(output::Source::new(entry.id, excerpt.offsets)),
            }));
        } else {
            page.status = Some("No completed command is available. Enable OSC 133 shell integration and run a command in the original pane.".into());
        }
    }
}

impl PageState {
    pub(super) fn restart_evidence(&mut self) {
        self.switch_away();
        // Reviewed evidence can contain deliberate omissions and masks.
        // Never treat it like a fresh, untouched capture after a restart.
        self.input_edited = self.initial_source().is_some();
    }

    fn initial_source(&self) -> Option<Task> {
        self.pane?;
        // History pages may refer to older commands or a filtered subset.
        if !self.turns.is_empty() || self.attachment.is_some() || self.source_tab.is_some() {
            return None;
        }
        self.task
            .filter(|task| matches!(task, Task::Viewport | Task::CommandOutput))
    }

    fn requested_source(&self, sequence: u64, request: Request) -> Option<Task> {
        if !self.loaded
            || self.sequence != sequence
            || !self.conversation_visible()
            || self.redaction.is_some()
        {
            return None;
        }
        let current = self.initial_source()?;
        match request {
            Request::Switch(task)
                if task != current && matches!(task, Task::Viewport | Task::CommandOutput) =>
            {
                Some(task)
            }
            // A click queued before the first edit cannot discard it.
            Request::Refresh { replace_edits } if replace_edits == self.input_edited => {
                Some(current)
            }
            _ => None,
        }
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
        // Refresh replaces just this source. The displaced text, including
        // any old command line, must never become the other tab's preview.
        if self.task != Some(draft.task) {
            draft.task = self
                .task
                .replace(draft.task)
                .expect("initial terminal source");
            self.alternate = Some(draft);
        }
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
                    .on_click(ctx.callback(move |_| {
                        message(Action::Source(id, sequence, Request::Switch(task)))
                    }))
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
        let replace_edits = self.input_edited;
        let note = if replace_edits {
            "Refresh from the original pane. This replaces edits and redactions."
        } else if source == Task::CommandOutput {
            "Capture the latest completed command from the original pane"
        } else {
            "Capture the visible text in the original pane again"
        };
        let refresh = title_tools::button("Refresh analysis preview")
            .grid_column(2)
            .is_enabled(idle && self.redaction.is_none());
        let icon = FontIcon::new()
            .glyph("\u{e72c}")
            .tooltip_with(title_tools::below(note));
        let action = move || {
            message(Action::Source(
                id,
                sequence,
                Request::Refresh { replace_edits },
            ))
        };
        let refresh = if replace_edits {
            const REPLACE: &str = "Replace edits and redactions";
            // Replacing a Menu callback during background pane redraws
            // invalidates an open flyout. Cache just its target, never text.
            let mut cached = self.refresh_menu.borrow_mut();
            let menu = if let Some((tab, revision, menu)) = cached.as_ref()
                && (*tab, *revision) == (id, sequence)
            {
                menu.clone()
            } else {
                let menu = Menu::new(
                    [
                        MenuItem::item("keep", "Keep current preview"),
                        MenuItem::item("replace", REPLACE),
                    ],
                    ctx.callback(move |choice: String| {
                        if choice == REPLACE {
                            action()
                        } else {
                            Message::ControlIdle
                        }
                    }),
                );
                *cached = Some((id, sequence, menu.clone()));
                menu
            };
            refresh.content(icon).menu(menu)
        } else {
            refresh
                .on_click(ctx.callback(move |_| action()))
                .content(icon)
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
                        .columns([GridLength::Auto, GridLength::Auto, GridLength::Auto])
                        .children((
                            tab(0, Task::Viewport, "Visible pane"),
                            tab(1, Task::CommandOutput, "Last command output"),
                            refresh,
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
        page.command = Some(command::Line::Omitted(Zeroizing::new(
            "private command".into(),
        )));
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
        assert!(
            page.requested_source(initial, Request::Switch(Task::Viewport))
                .is_some()
        );
        page.receive_viewport(Ok("private viewport\r\nnext row".into()));
        assert_eq!(page.evidence, "private viewport\rnext row");
        assert!(
            page.review.is_none()
                && !page.input_edited
                && page.command.is_none()
                && page.output_source.is_none()
        );
        assert!(
            page.requested_source(initial, Request::Switch(Task::CommandOutput))
                .is_none()
        );
        assert!(
            page.requested_source(page.sequence, Request::Switch(Task::CommandOutput))
                .is_some()
        );
        page.redact(redaction::Edit::Toggle);
        page.redact(redaction::Edit::Find("private".into()));
        assert!(
            page.requested_source(page.sequence, Request::Switch(Task::CommandOutput))
                .is_none()
        );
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
        assert_eq!(page.command.as_ref().unwrap().omitted(), "private command");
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
        assert!(
            page.requested_source(page.sequence, Request::Switch(Task::Viewport))
                .is_none()
        );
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
    fn refresh_requires_current_consent_and_replaces_only_the_chosen_source() {
        let mut page = command();
        page.question = "What changed?".into();
        page.receive_viewport(Ok("old screen".into()));
        let old = page.sequence;
        let refresh = Request::Refresh {
            replace_edits: false,
        };
        let replace = Request::Refresh {
            replace_edits: true,
        };
        assert!(page.requested_source(old, refresh) == Some(Task::Viewport));
        assert!(page.requested_source(old, replace).is_none());
        page.evidence = "old [redacted]".into();
        page.input_edited = true;
        assert!(page.requested_source(old, refresh).is_none());
        assert!(page.requested_source(old, replace) == Some(Task::Viewport));
        page.redact(redaction::Edit::Toggle);
        assert!(page.requested_source(old, replace).is_none());
        page.redact(redaction::Edit::Toggle);
        page.receive_viewport(Ok("   ".into()));
        assert_eq!(page.evidence, "old [redacted]");
        assert!(page.input_edited);
        page.receive_viewport(Ok("new screen".into()));
        assert_eq!(page.evidence, "new screen");
        assert!(!page.input_edited && page.command.is_none());
        assert!(page.requested_source(old, refresh).is_none());
        let other = page.alternate.take().unwrap();
        page.exchange_preview(other);
        assert_eq!(page.evidence, "edited [redacted]");
        assert_eq!(page.command.as_ref().unwrap().omitted(), "private command");
        assert_eq!(page.question, "What changed?");
        assert!(page.requested_source(page.sequence, replace) == Some(Task::CommandOutput));
    }

    #[test]
    fn a_restarted_request_protects_the_reviewed_version() {
        let mut page = command();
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
        page.restart_evidence();
        assert_eq!(page.evidence, "edited [redacted]");
        assert!(
            page.requested_source(
                page.sequence,
                Request::Refresh {
                    replace_edits: false
                }
            )
            .is_none()
        );
        assert!(
            page.requested_source(
                page.sequence,
                Request::Refresh {
                    replace_edits: true
                }
            ) == Some(Task::CommandOutput)
        );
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
