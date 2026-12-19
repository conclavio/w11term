use super::*;

/// The stream parser reports the cumulative, append-only answer. Batch just
/// the new UTF-8 bytes for the next UI tick, even if many events arrived.
#[derive(Default)]
pub(super) struct Updates {
    received: usize,
    delta: String,
    tick_queued: bool,
}

impl Updates {
    pub(super) fn receive(&mut self, answer: &str) {
        self.delta.push_str(&answer[self.received..]);
        self.received = answer.len();
    }

    pub(super) fn queue_tick(&mut self) -> bool {
        if self.delta.is_empty() || self.tick_queued {
            return false;
        }
        self.tick_queued = true;
        true
    }

    fn take(&mut self) -> Option<String> {
        self.tick_queued = false;
        (!self.delta.is_empty()).then(|| std::mem::take(&mut self.delta))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Completion {
    Ready,
    Limited,
    Interrupted,
}

#[derive(Default)]
pub(super) struct Preview {
    text: String,
    paused_at: Option<usize>,
    completion: Option<Completion>,
    pub(super) updates: Arc<std::sync::Mutex<Updates>>,
    end: ElementRef<Grid>,
    pub(super) find: Option<Box<find::Panel>>,
}

impl PageState {
    pub(super) fn stream_preview(&self) -> Option<(&Arc<()>, &Preview)> {
        if let Some(pending) = &self.pending {
            Some((&pending.ticket, pending.preview.as_ref()?))
        } else {
            self.paused_reply
                .as_ref()
                .map(|(ticket, preview)| (ticket, preview))
        }
    }

    pub(super) fn scroll_preview(&mut self, ticket: &Arc<()>, follow: bool) {
        if let Some(pending) = &mut self.pending
            && Arc::ptr_eq(ticket, &pending.ticket)
            && let Some(preview) = &mut pending.preview
        {
            preview.follow(follow);
        } else if follow {
            self.paused_reply.take_if(|(id, _)| Arc::ptr_eq(id, ticket));
        }
    }
}

impl Preview {
    pub(super) fn flush(&mut self) {
        let delta = self.updates.lock().unwrap().take();
        if let Some(delta) = delta {
            self.append(&delta);
        }
    }

    pub(super) fn interrupted(&self) -> bool {
        self.completion == Some(Completion::Interrupted)
    }

    pub(super) fn interrupt(mut self) -> Option<Self> {
        self.flush();
        if self.text.trim().is_empty() {
            return None;
        }
        self.include_buffered_text();
        self.completion = Some(Completion::Interrupted);
        Some(self)
    }

    pub(super) fn append(&mut self, delta: &str) {
        self.text.push_str(&display_safe(delta));
        if self.paused_at.is_none() {
            let _ = self.end.request_bring_into_view();
        }
    }

    pub(super) fn follow(&mut self, enabled: bool) {
        if enabled {
            self.find = None;
            self.paused_at = None;
            let _ = self.end.request_bring_into_view();
        } else {
            self.paused_at.get_or_insert(self.text.len());
        }
    }

    pub(super) fn has_buffered_text(&self) -> bool {
        self.paused_at.is_some_and(|end| end < self.text.len())
    }

    pub(super) fn search_snapshot(&self) -> String {
        self.visible().replace("\r\n", "\n").replace('\r', "\n")
    }

    pub(super) fn include_buffered_text(&mut self) {
        // Advance the pause point once. Further chunks must stay buffered.
        self.paused_at = Some(self.text.len());
        if let Some(mut panel) = self.find.take() {
            panel.extend_snapshot(self.search_snapshot());
            self.find = Some(panel);
        }
    }

    pub(super) fn visible(&self) -> &str {
        &self.text[..self.paused_at.unwrap_or(self.text.len())]
    }

    pub(super) fn finish(mut self, truncated: bool) -> Option<Self> {
        self.text.truncate(self.paused_at?);
        // The completed answer already owns the rest of the response.
        drop(self.updates.lock().unwrap().take());
        self.completion = Some(if truncated {
            Completion::Limited
        } else {
            Completion::Ready
        });
        Some(self)
    }

    pub(super) fn view(
        &self,
        page: &PageState,
        id: TabId,
        ticket: &Arc<()>,
        ctx: &mut ViewContext<TerminalApp>,
        tag: String,
    ) -> View {
        let paused = self.paused_at.is_some();
        let reader = self
            .find
            .as_ref()
            .map(|panel| panel.view(page, id, ctx, tag));
        let search = find::stream_button(
            id,
            ticket,
            !self.visible().is_empty() && reader.is_none(),
            ctx,
        );
        let continuation = page.full_reply_search();
        let continue_search = continuation.is_some();
        let viewport = ScrollViewer::new()
            .automation_id("openrouter-stream-viewport")
            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto);
        let viewport = if paused || self.text.is_empty() {
            viewport
        } else {
            let stream = ticket.clone();
            viewport.on_scroll_up(
                ctx.callback(move |_| message(Action::ScrollPreview(id, stream.clone(), false))),
            )
        };
        let ticket = ticket.clone();
        let caption = if let Some(status) = self.completion {
            match status {
                Completion::Ready => "Reply ready · scrolling paused",
                Completion::Limited => "Reply limit reached · scrolling paused",
                Completion::Interrupted => "Reply interrupted · local preview only",
            }
        } else if self.text.is_empty() {
            page.waiting_label()
        } else if self.has_buffered_text() {
            "Receiving reply · new text below"
        } else if paused {
            "Receiving reply · scrolling paused"
        } else {
            "Receiving reply"
        };
        // Only the body scrolls. The tab defines both dimensions even when the
        // next chunk is a single word or a command wider than the viewport.
        Grid::new()
            .margin(12.0)
            .row_spacing(10.0)
            .rows([GridLength::Auto, GridLength::Auto, GridLength::STAR])
            .children((
                TextBlock::new()
                    .text(page.assistance_title())
                    .font_size(22.0)
                    .text_trimming(TextTrimming::CharacterEllipsis),
                Grid::new()
                    .grid_row(1)
                    .column_spacing(8.0)
                    .columns([
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::STAR,
                        GridLength::Auto,
                    ])
                    .children((
                        if self.completion.is_some() {
                            View::empty()
                        } else {
                            panel_button(id, ctx)("Stop waiting", true, Action::Cancel)
                        },
                        Button::new()
                            .grid_column(1)
                            .is_enabled(!self.text.is_empty())
                            .on_click(ctx.callback(move |_| {
                                if let Some(selected) = &continuation {
                                    message(Action::Find(
                                        id,
                                        find::Action::FullReply(selected.clone()),
                                    ))
                                } else {
                                    message(Action::ScrollPreview(id, ticket.clone(), paused))
                                }
                            }))
                            .content(if continue_search {
                                "Find in full reply"
                            } else if self.interrupted() {
                                "Back to draft"
                            } else if self.completion.is_some() {
                                "Show formatted reply"
                            } else if paused {
                                "Resume scrolling"
                            } else {
                                "Pause scrolling"
                            }),
                        TextBlock::new()
                            .grid_column(2)
                            .text(caption)
                            .text_trimming(TextTrimming::CharacterEllipsis)
                            .vertical_alignment(VerticalAlignment::Center),
                        search,
                    )),
                Grid::new()
                    .grid_row(2)
                    .rows(if reader.is_some() {
                        [GridLength::Pixel(0.0), GridLength::STAR]
                    } else {
                        [GridLength::STAR, GridLength::Pixel(0.0)]
                    })
                    .children((
                        Border::new().background(Color::rgb(35, 37, 41)).content(
                            viewport.content(
                                StackPanel::new()
                                    .margin(14.0)
                                    .horizontal_alignment(HorizontalAlignment::Stretch)
                                    .children((
                                        selectable_text(self.visible(), "openrouter-preview"),
                                        Grid::new()
                                            .element_ref(&self.end)
                                            .height(1.0)
                                            .width(1.0)
                                            .horizontal_alignment(HorizontalAlignment::Left),
                                    )),
                            ),
                        ),
                        Grid::new()
                            .grid_row(1)
                            .children((reader.unwrap_or_else(View::empty),)),
                    )),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending_reply(page: &mut PageState, pause: bool) -> Arc<()> {
        let (ticket, _) = page.begin("Waiting", true);
        let mut preview = Preview::default();
        preview.append("first 雪");
        page.pending.as_mut().unwrap().preview = Some(preview);
        page.scroll_preview(&ticket, !pause);
        page.pending
            .as_mut()
            .unwrap()
            .preview
            .as_mut()
            .unwrap()
            .append(" buffered");
        ticket
    }

    fn reply(truncated: bool) -> Reply {
        Reply {
            text: "first 雪 buffered and final".into(),
            model: None,
            truncated,
            usage: None,
        }
    }

    #[test]
    fn a_paused_reader_survives_completion_without_delaying_or_duplicating_the_answer() {
        let mut page = PageState::default();
        let ticket = pending_reply(&mut page, true);
        page.finish(ticket.clone(), Ok(Outcome::Reply(reply(false))));
        assert!(page.pending.is_none() && !page.conversation_visible());
        assert_eq!(page.turns[0].reply.text, "first 雪 buffered and final");
        page.finish(ticket.clone(), Ok(Outcome::Reply(reply(false))));
        page.scroll_preview(&Arc::new(()), true);
        page.scroll_preview(&ticket, false);
        let (_, preview) = page.paused_reply.as_ref().unwrap();
        assert_eq!(preview.visible(), "first 雪");
        assert_eq!(preview.text, preview.visible());
        page.scroll_preview(&ticket, true);
        assert!(page.conversation_visible());
        assert_eq!(page.turns.len(), 1);
    }

    #[test]
    fn interrupted_reads_keep_the_draft_and_ignore_old_request_events() {
        let mut page = PageState::default();
        let first = pending_reply(&mut page, false);
        page.finish(first, Ok(Outcome::Reply(reply(false))));
        assert!(page.conversation_visible());
        page.question = "What next?".into();
        let second = pending_reply(&mut page, true);
        page.finish(second.clone(), Err("Disconnected".into()));
        page.scroll_preview(&second, true);
        page.finish(second, Ok(Outcome::Reply(reply(false))));
        let (reader, preview) = page.stream_preview().unwrap();
        assert!(preview.interrupted());
        assert_eq!(preview.visible(), "first 雪 buffered");
        let reader = reader.clone();
        page.scroll_preview(&reader, true);
        assert!(page.conversation_visible());
        assert_eq!(page.turns.len(), 1);
        assert_eq!(page.question, "What next?");
        assert_eq!(page.status.as_deref(), Some("Disconnected"));
    }

    #[test]
    fn paused_unrecorded_replies_keep_the_limit_notice() {
        let mut page = PageState::default();
        let third = pending_reply(&mut page, true);
        page.finish(third, Ok(Outcome::Unrecorded(reply(true))));
        let (_, preview) = page.paused_reply.as_ref().unwrap();
        assert_eq!(preview.completion, Some(Completion::Limited));
        assert!(page.status.as_deref().unwrap().contains("usage"));
        page.dismiss_analysis_panels();
        assert!(page.paused_reply.is_none());
    }

    #[test]
    fn connection_loss_drains_queued_and_unpublished_text_without_an_extra_tick() {
        for queue in [false, true] {
            let mut page = PageState::default();
            let (ticket, _) = page.begin("Waiting", true);
            let preview = Preview::default();
            let updates = preview.updates.clone();
            page.pending.as_mut().unwrap().preview = Some(preview);
            {
                let mut received = updates.lock().unwrap();
                assert!(!received.queue_tick());
                received.receive("first");
                if queue {
                    assert!(received.queue_tick());
                    assert!(!received.queue_tick());
                }
                received.receive("first 雪\u{202e}");
            }
            page.finish(ticket, Err("Disconnected".into()));
            let (_, partial) = page.stream_preview().unwrap();
            assert_eq!(partial.visible(), display_safe("first 雪\u{202e}"));
            assert!(page.turns.is_empty());
            assert!(updates.lock().unwrap().take().is_none());
            page.dismiss_analysis_panels();
            assert!(page.stream_preview().is_none());
        }
    }

    #[test]
    fn failed_empty_stream_goes_straight_back_to_the_request() {
        let mut page = PageState::default();
        let (ticket, _) = page.begin("Waiting", true);
        let mut preview = Preview::default();
        preview.append(" \n");
        page.pending.as_mut().unwrap().preview = Some(preview);
        page.finish(ticket, Err("No reply".into()));
        assert!(page.conversation_visible());
        assert_eq!(page.status.as_deref(), Some("No reply"));
    }

    #[test]
    fn coalesced_updates_preserve_the_entire_answer_without_repetition() {
        let mut updates = Updates::default();
        assert_eq!(updates.take(), None);
        let mut answer = "first\n".to_owned();
        updates.receive(&answer);
        answer.push_str(&"雪\n".repeat(2_000));
        updates.receive(&answer);
        assert_eq!(updates.take().as_deref(), Some(answer.as_str()));
        assert_eq!(updates.take(), None);
        answer.push_str("final 🎯");
        updates.receive(&answer);
        assert_eq!(updates.take().as_deref(), Some("final 🎯"));
    }

    #[test]
    fn pausing_keeps_a_stable_prefix_and_resuming_includes_escaped_updates() {
        let mut preview = Preview::default();
        preview.append("first 雪\n");
        preview.follow(false);
        preview.append("second\u{202e}\n");
        preview.follow(false);
        preview.append("third");
        assert_eq!(preview.visible(), "first 雪\n");
        preview.follow(true);
        assert_eq!(
            preview.visible(),
            display_safe("first 雪\nsecond\u{202e}\nthird")
        );
        assert!(!preview.visible().contains('\u{202e}'));
    }
}
