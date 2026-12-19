use super::*;

/// The stream parser reports the cumulative, append-only answer. Batch just
/// the new UTF-8 bytes for the next UI tick, even if many events arrived.
#[derive(Default)]
pub(super) struct Updates {
    received: usize,
    delta: String,
}

impl Updates {
    pub(super) fn receive(&mut self, answer: &str) {
        self.delta.push_str(&answer[self.received..]);
        self.received = answer.len();
    }

    pub(super) fn take(&mut self) -> Option<String> {
        (!self.delta.is_empty()).then(|| std::mem::take(&mut self.delta))
    }
}

#[derive(Default)]
pub(super) struct Preview {
    text: String,
    paused_at: Option<usize>,
    completion: Option<&'static str>,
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
    }

    pub(super) fn visible(&self) -> &str {
        &self.text[..self.paused_at.unwrap_or(self.text.len())]
    }

    pub(super) fn finish(mut self, truncated: bool) -> Option<Self> {
        self.text.truncate(self.paused_at?);
        self.completion = Some(if truncated {
            "Reply limit reached · scrolling paused"
        } else {
            "Reply ready · scrolling paused"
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
        let ticket = ticket.clone();
        let caption = if let Some(status) = self.completion {
            status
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
                            ScrollViewer::new()
                                .automation_id("openrouter-stream-viewport")
                                .horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
                                .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                                .content(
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
    fn only_paused_successful_requests_hold_the_preview() {
        let mut page = PageState::default();
        let first = pending_reply(&mut page, false);
        page.finish(first, Ok(Outcome::Reply(reply(false))));
        assert!(page.conversation_visible());
        let second = pending_reply(&mut page, true);
        page.finish(second, Err("Disconnected".into()));
        assert!(page.conversation_visible());
        assert_eq!(page.turns.len(), 1);
        let third = pending_reply(&mut page, true);
        page.finish(third, Ok(Outcome::Unrecorded(reply(true))));
        let (_, preview) = page.paused_reply.as_ref().unwrap();
        assert_eq!(
            preview.completion,
            Some("Reply limit reached · scrolling paused")
        );
        assert!(page.status.as_deref().unwrap().contains("usage"));
        page.dismiss_analysis_panels();
        assert!(page.paused_reply.is_none());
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
