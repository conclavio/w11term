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
    end: ElementRef<Grid>,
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
            self.paused_at = None;
            let _ = self.end.request_bring_into_view();
        } else {
            self.paused_at.get_or_insert(self.text.len());
        }
    }

    fn visible(&self) -> &str {
        &self.text[..self.paused_at.unwrap_or(self.text.len())]
    }

    pub(super) fn view(
        &self,
        page: &PageState,
        id: TabId,
        ticket: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let paused = self.paused_at.is_some();
        let ticket = ticket.clone();
        let caption = if self.text.is_empty() {
            page.waiting_label()
        } else if self.paused_at.is_some_and(|end| end < self.text.len()) {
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
                    .columns([GridLength::Auto, GridLength::Auto, GridLength::STAR])
                    .children((
                        panel_button(id, ctx)("Stop waiting", true, Action::Cancel),
                        Button::new()
                            .grid_column(1)
                            .is_enabled(!self.text.is_empty())
                            .on_click(ctx.callback(move |_| {
                                message(Action::ScrollPreview(id, ticket.clone(), paused))
                            }))
                            .content(if paused {
                                "Resume scrolling"
                            } else {
                                "Pause scrolling"
                            }),
                        TextBlock::new()
                            .grid_column(2)
                            .text(caption)
                            .text_trimming(TextTrimming::CharacterEllipsis)
                            .vertical_alignment(VerticalAlignment::Center),
                    )),
                Border::new()
                    .grid_row(2)
                    .background(Color::rgb(35, 37, 41))
                    .content(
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
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
