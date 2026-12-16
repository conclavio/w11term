//! Local terminal previews for one initial question. Only the selected one enters
//! a review, a completed conversation, or a saved/exported transcript.
use super::*;
use w11term::events::CommandLink;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Viewport,
    Latest,
    InView,
}

// Keep the original identity only. Read the output lazily and never fall
// back to the latest command if this capture is evicted or the pane reconnects.
#[derive(Clone, Copy)]
pub(super) struct Scrollback {
    pub(super) link: CommandLink,
    active: bool,
}

impl Scrollback {
    pub(super) fn older(frame: &Snapshot, selected: Option<u64>) -> Option<Self> {
        let link = frame.command_in_view()?;
        (frame.command_history.back()?.id != link.id
            && command_history::can_analyze(frame.command_for_link(link)?))
        .then_some(Self {
            link,
            active: selected == Some(link.id),
        })
    }
}

#[derive(Clone, Copy)]
pub enum Request {
    Switch(Choice),
    Refresh { replace_edits: bool },
}

pub(super) struct Draft {
    choice: Choice,
    evidence: String,
    edited: bool,
    command: Option<command::Line>,
    output: Option<output::Source>,
}

pub(super) fn setup_button(target: ConversationTarget, ctx: &ViewContext<TerminalApp>) -> View {
    Button::new()
        .style(ButtonStyle::Subtle)
        .on_click(ctx.callback(move |_| message(Action::SetupHistory(target))))
        .content("Set up command history…")
        .tooltip_with(title_tools::below(
            "Open shell setup for this pane. Your preview and question stay here.",
        ))
}

impl TerminalApp {
    pub(in crate::app) fn history_return_tab(&self, target: ConversationTarget) -> Option<TabId> {
        let Page::OpenRouter(page) = &self.tabs.get(target.analysis)?.page else {
            return None;
        };
        (page.source_target(target.analysis, target.origin) == Some(target))
            .then_some(target.analysis)
    }

    pub(super) fn setup_history_from_analysis(
        &mut self,
        target: ConversationTarget,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(target.analysis) {
            return;
        }
        let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page) else {
            return;
        };
        if page.history_setup_target(target.analysis, self) == Some(target) {
            self.open_history_for_setup(target.origin.pane, target, ctx);
        }
    }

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
        let Some(choice) = page.requested_source(sequence, request) else {
            return;
        };
        page.review = None;
        page.status = None;
        // Switching back is local, even if the original session has since ended.
        // Never silently replace a preview the user has seen or redacted.
        if matches!(request, Request::Switch(_))
            && let Some(draft) = page.take_preview(choice)
        {
            page.exchange_preview(draft);
            self.resize_command_preview(id);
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
        if choice == Choice::Viewport {
            let (ticket, _) = page.begin("Preparing visible terminal text…", false);
            run(ctx, id, ticket, move |_| {
                Ok(Outcome::SourceViewport(Evidence::Viewport(frame).read()))
            });
            return;
        }
        let entry = if choice == Choice::InView {
            page.scrollback.and_then(|s| frame.command_for_link(s.link))
        } else {
            frame.command_history.back()
        };
        if let Some(entry) = entry
            && let Some(excerpt) =
                command_history::analysis_excerpt_with_budget(entry, None, page.input_limit.bytes())
        {
            let evidence = page.prepare_text(&excerpt.text);
            page.exchange_preview(Draft {
                choice,
                evidence,
                edited: false,
                command: command::Line::from_capture(entry),
                output: Some(output::Source::new(
                    entry.id,
                    excerpt.offsets,
                    excerpt.focus,
                )),
            });
        } else if choice == Choice::InView {
            page.status = Some(
                "The command originally in view is no longer available. Your preview is unchanged."
                    .into(),
            );
        } else {
            page.status = Some("No completed command is available. In the original pane, open More → Panes → Shell integration, paste the copied setup at the prompt, then run the command again.".into());
        }
    }
}

impl PageState {
    fn needs_history(&self) -> bool {
        // Even after a terminal reset a cached preview may contain user edits.
        // The original tab must continue to lead to that snapshot.
        self.loaded
            && self.conversation_visible()
            && self.redaction.is_none()
            && self.reviewed_prompt.is_none()
            && (self.can_attach()
                || (matches!(
                    self.initial_source(),
                    Some(Choice::Viewport | Choice::InView)
                ) && !self
                    .alternates
                    .iter()
                    .any(|draft| draft.choice == Choice::Latest)))
    }

    pub(super) fn history_setup_target(
        &self,
        id: TabId,
        app: &TerminalApp,
    ) -> Option<ConversationTarget> {
        if !self.needs_history() {
            return None;
        }
        let (pane, generation) = self.terminal()?;
        let (origin, frame) = app.analysis_source(pane, generation)?;
        if !frame.command_history.is_empty() || !app.has_shell_setup(pane) {
            return None;
        }
        self.source_target(id, origin)
    }

    pub(super) fn restart_evidence(&mut self) {
        let scrollback = self.scrollback;
        self.switch_away();
        self.scrollback = scrollback;
        // Reviewed evidence can contain deliberate omissions and masks.
        // Never treat it like a fresh, untouched capture after a restart.
        self.input_edited = self.initial_source().is_some();
    }

    fn current_choice(&self) -> Option<Choice> {
        match self.task? {
            Task::Viewport => Some(Choice::Viewport),
            Task::CommandOutput if self.scrollback.is_some_and(|s| s.active) => {
                Some(Choice::InView)
            }
            Task::CommandOutput => Some(Choice::Latest),
            _ => None,
        }
    }

    fn initial_source(&self) -> Option<Choice> {
        self.pane?;
        // History pages may refer to older commands or a filtered subset.
        if !self.turns.is_empty() || self.attachment.is_some() || self.source_tab.is_some() {
            return None;
        }
        self.current_choice()
    }

    fn requested_source(&self, sequence: u64, request: Request) -> Option<Choice> {
        if !self.loaded
            || self.sequence != sequence
            || !self.conversation_visible()
            || self.redaction.is_some()
        {
            return None;
        }
        let current = self.initial_source()?;
        match request {
            Request::Switch(choice)
                if choice != current && (choice != Choice::InView || self.scrollback.is_some()) =>
            {
                Some(choice)
            }
            // A click queued before the first edit cannot discard it.
            Request::Refresh { replace_edits } if replace_edits == self.input_edited => {
                Some(current)
            }
            _ => None,
        }
    }

    fn take_preview(&mut self, choice: Choice) -> Option<Draft> {
        let index = self
            .alternates
            .iter()
            .position(|draft| draft.choice == choice)?;
        Some(self.alternates.remove(index))
    }

    fn exchange_preview(&mut self, mut draft: Draft) {
        let Some(previous) = self.current_choice() else {
            return;
        };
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
        if draft.choice != previous {
            self.task = Some(match draft.choice {
                Choice::Viewport => Task::Viewport,
                Choice::Latest | Choice::InView => Task::CommandOutput,
            });
            if let Some(scroll) = &mut self.scrollback {
                scroll.active = draft.choice == Choice::InView;
            }
            draft.choice = previous;
            self.alternates.push(draft);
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
        self.exchange_preview(Draft {
            choice: Choice::Viewport,
            evidence,
            edited: false,
            command: None,
            output: None,
        });
    }

    pub(super) fn take_edited_alternates(&mut self) -> Vec<Draft> {
        let mut edits = std::mem::take(&mut self.alternates);
        edits.retain(|draft| draft.edited);
        if !self.input_edited
            && self.question.is_empty()
            && !self.redaction_pending()
            && self.attachment.is_none()
            && let Some(draft) = edits.pop()
        {
            // Archive an edited preview in place of an untouched capture.
            self.exchange_preview(draft);
            self.alternates.clear();
        }
        edits
    }

    pub(super) fn source_picker(
        &self,
        id: TabId,
        app: &TerminalApp,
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
        } else if source == Choice::InView {
            "Read the same command again from its original capture"
        } else if source == Choice::Latest {
            "Capture the latest completed command from the original pane"
        } else {
            "Capture the visible text in the original pane again"
        };
        let refresh = title_tools::button("Refresh analysis preview")
            .grid_column(3)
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
                .content(Grid::new().columns([GridLength::Auto; 4]).children((
                    tab(0, Choice::Viewport, "Visible pane"),
                    if self.scrollback.is_some() {
                        tab(1, Choice::InView, "Command in view")
                    } else {
                        View::empty()
                    },
                    if let Some(target) = self.history_setup_target(id, app) {
                        Grid::new()
                            .grid_column(2)
                            .children((setup_button(target, ctx),))
                    } else {
                        tab(2, Choice::Latest, "Last command output")
                    },
                    refresh,
                ))),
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
        page.output_source = Some(output::Source::new(7, Default::default(), None));
        page.command = Some(command::Line::Omitted(Zeroizing::new(
            "private command".into(),
        )));
        page.evidence = "edited [redacted]".into();
        page.input_edited = true;
        page
    }

    #[test]
    fn setup_never_displaces_an_edited_command_preview() {
        let mut page = command();
        assert!(!page.needs_history());
        page.input_edited = true;
        page.evidence = "redacted local review".into();
        page.exchange_preview(Draft {
            choice: Choice::Viewport,
            evidence: "visible".into(),
            command: None,
            output: None,
            edited: false,
        });
        assert!(!page.needs_history());
        assert_eq!(
            page.take_preview(Choice::Latest).unwrap().evidence,
            "redacted local review"
        );
        assert!(page.needs_history());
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
            page.requested_source(initial, Request::Switch(Choice::Viewport))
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
            page.requested_source(initial, Request::Switch(Choice::Latest))
                .is_none()
        );
        assert!(
            page.requested_source(page.sequence, Request::Switch(Choice::Latest))
                .is_some()
        );
        page.redact(redaction::Edit::Toggle);
        page.redact(redaction::Edit::Find("private".into()));
        assert!(
            page.requested_source(page.sequence, Request::Switch(Choice::Latest))
                .is_none()
        );
        page.redact(redaction::Edit::Apply);
        page.redact(redaction::Edit::Toggle);
        page.switch_away();
        let id = page.sequence;
        page.resume(id);
        assert_eq!(page.evidence, "[redacted] viewport\rnext row");
        let other = page.take_preview(Choice::Latest).unwrap();
        page.exchange_preview(other);
        assert_eq!(page.evidence, "edited [redacted]");
        assert!(page.task == Some(Task::CommandOutput) && page.output_source.is_some());
        assert_eq!(page.command.as_ref().unwrap().omitted(), "private command");
        assert_eq!(page.question, "Which warning matters?");
    }

    #[test]
    fn scrollback_latest_and_viewport_are_independent_even_after_resuming() {
        let mut page = command();
        let link = CommandLink {
            generation: 22,
            id: 3,
        };
        assert!(
            page.requested_source(page.sequence, Request::Switch(Choice::InView))
                .is_none()
        );
        page.scrollback = Some(Scrollback {
            link,
            active: false,
        });
        page.question = "What went wrong?".into();
        page.receive_viewport(Ok("viewport".into()));
        page.input_edited = true;
        let revision = page.sequence;
        page.exchange_preview(Draft {
            choice: Choice::InView,
            evidence: "older [redacted]".into(),
            edited: true,
            command: Some(command::Line::Omitted(Zeroizing::new("earlier".into()))),
            output: Some(output::Source::new(link.id, Default::default(), None)),
        });
        assert!(
            page.requested_source(revision, Request::Switch(Choice::Latest))
                .is_none()
        );
        assert_eq!(page.initial_source(), Some(Choice::InView));
        assert_eq!(page.alternates.len(), 2);
        page.switch_away();
        assert!(page.alternates.is_empty() && page.scrollback.is_none());
        page.resume(page.sequence);
        assert_eq!(page.initial_source(), Some(Choice::InView));
        assert_eq!(page.scrollback.unwrap().link, link);
        for (choice, text, line) in [
            (Choice::Latest, "edited [redacted]", Some("private command")),
            (Choice::Viewport, "viewport", None),
            (Choice::InView, "older [redacted]", Some("earlier")),
        ] {
            let other = page.take_preview(choice).unwrap();
            page.exchange_preview(other);
            assert_eq!(page.evidence, text);
            assert_eq!(page.initial_source(), Some(choice));
            assert_eq!(page.command.as_ref().map(|c| c.omitted()), line);
            assert_eq!(page.alternates.len(), 2);
            assert_eq!(page.question, "What went wrong?");
        }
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
        assert!(page.alternates.is_empty());
        page.restart_evidence();
        assert_eq!(page.initial_source(), Some(Choice::InView));
        assert_eq!(page.scrollback.unwrap().link, link);
    }

    #[test]
    fn archiving_two_edited_outputs_discards_an_untouched_viewport() {
        let mut page = command();
        page.scrollback = Some(Scrollback {
            link: CommandLink {
                generation: 22,
                id: 3,
            },
            active: false,
        });
        page.exchange_preview(Draft {
            choice: Choice::InView,
            evidence: "old edit".into(),
            edited: true,
            command: None,
            output: Some(output::Source::new(3, Default::default(), None)),
        });
        page.receive_viewport(Ok("untouched sensitive text".into()));
        page.switch_away();
        page.resume(page.sequence);
        assert_eq!(page.initial_source(), Some(Choice::InView));
        assert_eq!(page.evidence, "old edit");
        assert!(page.take_preview(Choice::Viewport).is_none());
        assert_eq!(
            page.take_preview(Choice::Latest).unwrap().evidence,
            "edited [redacted]"
        );
    }

    #[test]
    fn only_edited_sources_survive_in_recent_drafts() {
        let mut page = command();
        page.receive_viewport(Ok("untouched screen".into()));
        page.switch_away();
        page.resume(page.sequence);
        assert_eq!(page.evidence, "edited [redacted]");
        assert!(page.task == Some(Task::CommandOutput) && page.alternates.is_empty());
        page.input_edited = false;
        page.receive_viewport(Ok("another untouched screen".into()));
        page.switch_away();
        assert!(page.recent.is_empty() && page.alternates.is_empty());
    }

    #[test]
    fn a_failed_or_stale_capture_cannot_replace_the_input() {
        let mut page = command();
        let (ticket, _) = page.begin("capturing", false);
        assert!(
            page.requested_source(page.sequence, Request::Switch(Choice::Viewport))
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
        assert!(page.alternates.is_empty() && page.command.is_some());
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
        assert!(page.requested_source(old, refresh) == Some(Choice::Viewport));
        assert!(page.requested_source(old, replace).is_none());
        page.evidence = "old [redacted]".into();
        page.input_edited = true;
        assert!(page.requested_source(old, refresh).is_none());
        assert!(page.requested_source(old, replace) == Some(Choice::Viewport));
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
        let other = page.take_preview(Choice::Latest).unwrap();
        page.exchange_preview(other);
        assert_eq!(page.evidence, "edited [redacted]");
        assert_eq!(page.command.as_ref().unwrap().omitted(), "private command");
        assert_eq!(page.question, "What changed?");
        assert!(page.requested_source(page.sequence, replace) == Some(Choice::Latest));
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
            ) == Some(Choice::Latest)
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
        assert!(page.alternates.is_empty() && page.initial_source().is_none());
        assert_eq!(page.evidence, "approved");
        assert!(page.turns[0].attachment.is_none());
    }
}
