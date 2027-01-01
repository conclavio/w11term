use super::*;
use crate::ui_timer::RetryTimer;
use tokio::sync::oneshot::error::TryRecvError;
use w11term::events::CommandLink;
use wezterm_term::CompletedCommand;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    conversation: ConversationTarget,
    command: u64,
    start: u64,
}

pub enum Action {
    Start(Selection),
    Finished(Arc<Selection>),
    Attach(Arc<Selection>, ConversationTarget),
    Stop(Arc<Selection>),
}

// Neither the command line nor the output is stored with the tracking request.
pub(super) struct State {
    selected: Arc<Selection>,
    waiting: Option<RetryTimer>,
}

impl Selection {
    fn retained(self, frame: &Snapshot) -> Option<&Arc<CompletedCommand>> {
        let link = CommandLink {
            generation: self.conversation.origin.connection,
            id: self.command,
        };
        frame
            .command_for_link(link)
            .filter(|entry| entry.start_token == Some(self.start))
    }

    fn result(self, app: &TerminalApp) -> Option<Arc<CompletedCommand>> {
        let origin = self.conversation.origin;
        let (current, session) = app.tracking_session(origin.pane, origin.connection)?;
        if current != origin {
            return None;
        }
        self.retained(&session.live_snapshot())
            .filter(|entry| command_history::can_analyze(entry))
            .cloned()
    }
}

fn event(id: TabId, action: Action) -> Message {
    message(super::Action::Tracking(id, action))
}

impl State {
    fn start(
        selected: Selection,
        session: &Session,
        ctx: &ComponentContext<TerminalApp>,
    ) -> windows::core::Result<Self> {
        let mut watch = command_history::CompletionWatch::start(&session.input, selected.start);
        let selected = Arc::new(selected);
        let ticket = selected.clone();
        let frames = session.frames.clone();
        let sender = ctx.sender();
        // Hidden panes do not drive UI updates. Wake the analysis only once,
        // allowing the committed frame to catch up with the completion event.
        let mut publishing: Option<Instant> = None;
        let timer = RetryTimer::with_next_delay(250, move || {
            if publishing.is_none() {
                match watch.response.try_recv() {
                    Err(TryRecvError::Empty) => return 250,
                    Ok(Ok(_)) => publishing = Some(Instant::now()),
                    _ => (),
                }
            }
            if publishing.is_some_and(|since| since.elapsed() < Duration::from_secs(2))
                && ticket.retained(&frames.load()).is_none()
            {
                return 50;
            }
            let _ = sender.send(event(
                ticket.conversation.analysis,
                Action::Finished(ticket.clone()),
            ));
            1000
        })?;
        Ok(Self {
            selected,
            waiting: Some(timer),
        })
    }
}

impl PageState {
    fn tracking_candidate<'a>(
        &self,
        id: TabId,
        app: &'a TerminalApp,
    ) -> Option<(Selection, &'a Session)> {
        if self.tracked.is_some() || self.reviewed_prompt.is_some() || self.review.is_some() {
            return None;
        }
        let (pane, generation) = self.terminal()?;
        let (origin, session) = app.tracking_session(pane, generation)?;
        let conversation = self.conversation_target(id, origin)?;
        let (live, running) = session.running_command_snapshot()?;
        (live == generation).then_some((
            Selection {
                conversation,
                command: running.id,
                start: running.start_token,
            },
            session,
        ))
    }

    pub(super) fn tracking_controls(
        &self,
        id: TabId,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
    ) -> Option<View> {
        let Some(state) = &self.tracked else {
            let (selected, _) = self.tracking_candidate(id, app)?;
            let label = "Track running command";
            return Some(
                Button::new()
                    .is_enabled(idle)
                    .automation_name(label)
                    .on_click(ctx.callback(move |_| event(id, Action::Start(selected))))
                    .content(
                        TextBlock::new()
                            .text(label)
                            .tooltip_with(title_tools::below(format!(
                                "Track command {} for this follow-up without sending its output",
                                selected.command
                            ))),
                    ),
            );
        };
        let ticket = state.selected.clone();
        let stop = "Stop tracking command";
        let status: View =
            if state.waiting.is_some() {
                TextBlock::new()
                    .vertical_alignment(VerticalAlignment::Center)
                    .text(format!("Tracking command {}", ticket.command))
                    .into()
            } else if let Some(entry) = ticket.result(app) {
                let selected = ticket.clone();
                let conversation = self.conversation_target(id, ticket.conversation.origin)?;
                let label = "Attach tracked result";
                Button::new()
                    .is_enabled(idle && self.review.is_none())
                    .automation_name(label)
                    .on_click(ctx.callback(move |_| {
                        event(id, Action::Attach(selected.clone(), conversation))
                    }))
                    .content(format!(
                        "{label} · {}",
                        command_history::command_status(&entry)
                    ))
            } else {
                TextBlock::new()
                    .vertical_alignment(VerticalAlignment::Center)
                    .text("Tracked result unavailable")
                    .tooltip_with(title_tools::below(
                        "Check the original connection and retained command history.",
                    ))
            };
        Some(
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(4.0)
                .children((
                    status,
                    title_tools::button(stop)
                        .on_click(ctx.callback(move |_| event(id, Action::Stop(ticket.clone()))))
                        .content(
                            FontIcon::new()
                                .glyph("\u{e711}")
                                .tooltip_with(title_tools::below(stop)),
                        ),
                )),
        )
    }
}

impl TerminalApp {
    fn tracking_session(
        &self,
        pane: u64,
        generation: u64,
    ) -> Option<(clipboard_paste::Origin, &Session)> {
        let (origin, _) = self.analysis_source(pane, generation)?;
        let Page::Terminal(live) = &self.tabs.get(self.tab_for_pane(origin.pane)?)?.page else {
            return None;
        };
        (live.session.events.shell_generation() == Some(generation))
            .then_some((origin, &live.session))
    }

    pub(super) fn tracking_action(
        &mut self,
        id: TabId,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        if let Action::Finished(ticket) = &action {
            if let Some(state) = self
                .openrouter_page(id)
                .and_then(|page| page.tracked.as_mut())
                && Arc::ptr_eq(&state.selected, ticket)
            {
                state.waiting = None;
            }
            return;
        }
        if self.tabs.active_id() != Some(id)
            || self.picker.is_some()
            || self.switcher.is_some()
            || !self.can_open_window_dialog()
        {
            return;
        }
        let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page) else {
            return;
        };
        if !page.conversation_visible() || !page.can_attach() || page.reviewed_prompt.is_some() {
            return;
        }
        match action {
            Action::Start(selected) => {
                let start = page
                    .tracking_candidate(id, self)
                    .filter(|(current, _)| *current == selected)
                    .and_then(|(_, session)| State::start(selected, session, ctx).ok());
                if let Some(page) = self
                    .openrouter_page(id)
                    .filter(|page| page.tracked.is_none())
                {
                    page.status = start.is_none().then(|| "Could not track that command. Check the original pane and command history.".into());
                    page.tracked = start;
                }
            }
            Action::Stop(ticket) if page.owns_tracking(&ticket) => {
                if let Some(page) = self.openrouter_page(id) {
                    page.tracked = None;
                }
            }
            Action::Attach(ticket, conversation)
                if page.owns_tracking(&ticket)
                    && page.review.is_none()
                    && page.conversation_target(id, ticket.conversation.origin)
                        == Some(conversation)
                    && page
                        .tracked
                        .as_ref()
                        .is_some_and(|state| state.waiting.is_none()) =>
            {
                let staged = ticket.result(self).is_some_and(|entry| {
                    let target = FollowUpTarget {
                        conversation,
                        command: ticket.command,
                    };
                    self.attach_to_follow_up(
                        target,
                        &entry,
                        command_history::analysis_excerpt_with_budget(&entry, None, target.limit()),
                        ctx,
                    )
                });
                if let Some(page) = self.openrouter_page(id) {
                    page.tracked = None;
                    if !staged {
                        page.status = Some("Tracked result unavailable. Check command history. Your question is unchanged.".into());
                    }
                }
            }
            _ => (),
        }
    }
}

impl PageState {
    fn owns_tracking(&self, ticket: &Arc<Selection>) -> bool {
        self.tracked
            .as_ref()
            .is_some_and(|state| Arc::ptr_eq(&state.selected, ticket))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection() -> Selection {
        Selection {
            conversation: ConversationTarget {
                analysis: 10,
                origin: clipboard_paste::Origin {
                    pane: 3,
                    group: 4,
                    connection: 7,
                },
                sequence: 2,
                turns: 1,
                limit: Default::default(),
            },
            command: 1,
            start: 1,
        }
    }

    #[test]
    fn capture_requires_the_original_start_and_login_even_when_ids_match() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(TerminalSize::default(), tx);
        term.advance_bytes(
            b"\x1b]133;C\x07first\x1b]133;D;17\x07\r\n\x1b]133;C\x07later\x1b]133;D;0\x07",
        );
        let mut frame = Snapshot::capture(&term, None, 0, 0, String::new(), 0);
        frame.connection_generation = 7;
        let mut selected = selection();
        selected.command = frame.command_history[0].id;
        selected.start = frame.command_history[0].start_token.unwrap();
        assert_eq!(selected.retained(&frame).unwrap().exit_code, Some(17));
        let replaced = Selection {
            start: selected.start + 1,
            ..selected
        };
        assert!(replaced.retained(&frame).is_none());
        frame.connection_generation = 8;
        assert!(selected.retained(&frame).is_none());
        frame.connection_generation = 7;
        Arc::make_mut(&mut frame.command_history).pop_front();
        assert!(selected.retained(&frame).is_none());
    }

    #[test]
    fn late_completions_cannot_target_a_rearmed_or_replaced_draft() {
        let mut page = PageState::default();
        page.question = "keep me".into();
        let old = Arc::new(selection());
        let new = Arc::new(selection());
        page.tracked = Some(State {
            selected: new.clone(),
            waiting: None,
        });
        assert!(!page.owns_tracking(&old));
        assert!(page.owns_tracking(&new));
        page.detach();
        assert!(!page.owns_tracking(&new));
        assert_eq!(page.question, "keep me");
    }
}
