//! Read or quote one part of a saved exchange without restoring its conversation.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub key: u64,
    pub index: usize,
}

impl Position {
    pub(super) fn excerpt(self, entries: &[Entry], part: SavedPart) -> Option<&str> {
        let transcript = &entries
            .iter()
            .find(|entry| entry.id == self.key)?
            .transcript;
        let turn = transcript.turns.get(self.index)?;
        match part {
            SavedPart::Reply => Some(&turn.reply.text),
            SavedPart::Input => (self.index == 0).then_some(transcript.evidence.as_str()),
            SavedPart::Attachment => turn.attachment.as_deref(),
        }
    }

    pub(super) fn start(item: &Entry, search: &search::Search) -> Option<Self> {
        let last = item.transcript.turns.len().checked_sub(1)?;
        Some(Self {
            key: item.id,
            index: search.matching_turn(item.id).unwrap_or(last).min(last),
        })
    }

    pub(super) fn step(self, entries: &[Entry], forward: bool) -> Option<Self> {
        let index = if forward {
            self.index.checked_add(1)?
        } else {
            self.index.checked_sub(1)?
        };
        entries
            .iter()
            .find(|entry| entry.id == self.key)?
            .transcript
            .turns
            .get(index)?;
        Some(Self { index, ..self })
    }
}

fn quoted(text: &str) -> View {
    ScrollViewer::new().max_height(170.0).content(
        TextBlock::new()
            .text(w11term::diagnostic_text::approval_multiline_text(text))
            .text_wrapping(TextWrapping::Wrap)
            .is_text_selection_enabled(true),
    )
}

pub(super) fn fields(
    entries: &[Entry],
    position: Position,
    answer: &std::cell::OnceCell<View>,
    attach_from: Option<(&search::Search, &'static str)>,
    id: TabId,
    ctx: &ViewContext<TerminalApp>,
    fields: &mut Vec<KeyedView>,
) {
    let can_attach = attach_from.is_some();
    let key = position.key;
    let Some(item) = entries.iter().find(|entry| entry.id == key) else {
        return;
    };
    let transcript = &item.transcript;
    let Some(turn) = transcript.turns.get(position.index) else {
        return;
    };
    let step = |label: &str, glyph: &'static str, forward: bool| {
        title_tools::button(label)
            .is_enabled(position.step(entries, forward).is_some())
            .on_click(ctx.callback(move |_| event(id, Action::Step(position, forward))))
            .content(
                FontIcon::new()
                    .glyph(glyph)
                    .tooltip_with(title_tools::below(label)),
            )
    };
    let attach = |part, subject: &str| -> View {
        let Some((_, target)) = attach_from else {
            return View::empty();
        };
        let label = format!("Attach saved {subject} to {target}");
        title_tools::button(&label)
            .on_click(ctx.callback(move |_| event(id, Action::Attach(position, part))))
            .content(
                FontIcon::new()
                    .glyph("\u{e723}")
                    .tooltip_with(title_tools::below(label)),
            )
    };
    let heading = |label: &str, action: View| {
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                TextBlock::new()
                    .text(label)
                    .vertical_alignment(VerticalAlignment::Center)
                    .text_wrapping(TextWrapping::Wrap),
                Border::new().grid_column(1).content(action),
            ))
    };
    fields.push(KeyedView::new(
        "back",
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(8.0)
            .children((
                Button::new()
                    .on_click(ctx.callback(move |_| event(id, Action::Cancel)))
                    .content("Back to results"),
                Button::new()
                    .on_click(ctx.callback(move |_| event(id, Action::Resume(position))))
                    .content("Open conversation"),
            )),
    ));
    fields.push(line(
        "explain",
        if can_attach {
            "Use a paperclip to quote one item. Opening the conversation keeps your edits in Recent analyses."
        } else {
            "Preview only. Opening the conversation keeps your edits in Recent analyses."
        },
    ));
    fields.push(KeyedView::new(
        "title",
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                TextBlock::new()
                    .text(approval_text_preview(&item.title, 96))
                    .text_wrapping(TextWrapping::Wrap)
                    .vertical_alignment(VerticalAlignment::Center)
                    .font_size(19.0)
                    .font_weight(FontWeight::SEMI_BOLD),
                title_tools::button("Rename saved analysis")
                    .grid_column(1)
                    .on_click(ctx.callback(move |_| event(id, Action::StartRename(position))))
                    .content(
                        FontIcon::new()
                            .glyph("\u{e70f}")
                            .tooltip_with(title_tools::below("Rename saved analysis")),
                    ),
            )),
    ));
    fields.push(KeyedView::new(
        "steps",
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(8.0)
            .children((
                step("Previous saved reply", "\u{e76b}", false),
                TextBlock::new()
                    .vertical_alignment(VerticalAlignment::Center)
                    .text(format!(
                        "Reply {} of {}",
                        position.index + 1,
                        transcript.turns.len()
                    )),
                step("Next saved reply", "\u{e76c}", true),
                attach(SavedPart::Reply, "reply"),
            )),
    ));
    if let Some((snippet, hit)) = attach_from.and_then(|(search, _)| search.passage(position)) {
        let ticket = hit.ticket.clone();
        fields.push(KeyedView::new(
            "quote-match",
            heading(
                snippet,
                Button::new()
                    .automation_name("Quote matching lines")
                    .style(ButtonStyle::Subtle)
                    .on_click(
                        ctx.callback(move |_| {
                            event(id, Action::QuoteMatch(position, ticket.clone()))
                        }),
                    )
                    .content(TextBlock::new().text("Quote matching lines").tooltip_with(
                        title_tools::below(
                            "Attach the match and up to two lines on either side to your question.",
                        ),
                    )),
            ),
        ));
    }
    if position.index == 0 {
        fields.push(KeyedView::new(
            "source",
            heading(transcript.task.purpose(), attach(SavedPart::Input, "input")),
        ));
        fields.push(KeyedView::new("input", quoted(&transcript.evidence)));
    }
    if let Some(output) = &turn.attachment {
        fields.push(KeyedView::new(
            "attachment-title",
            heading(output.label(), attach(SavedPart::Attachment, "evidence")),
        ));
        fields.push(KeyedView::new("attachment", quoted(output)));
    }
    if !turn.question.is_empty() {
        fields.push(KeyedView::new(
            "question",
            TextBlock::new()
                .text(w11term::diagnostic_text::approval_multiline_text(
                    &turn.question,
                ))
                .font_weight(FontWeight::SEMI_BOLD)
                .text_wrapping(TextWrapping::Wrap)
                .is_text_selection_enabled(true),
        ));
    }
    let response = answer.get_or_init(|| read_only_answer(&turn.reply.text));
    fields.push(KeyedView::new(
        format!("answer-{}", position.index),
        Border::new()
            .padding(Thickness::uniform(14.0))
            .background(Color::rgb(35, 37, 41))
            .content(response.clone()),
    ));
    fields.push(line("price", billing::price(&turn.reply)));
    if turn.reply.truncated {
        fields.push(line(
            "limit",
            "The model reached its reply limit. This answer may be incomplete.",
        ));
    }
}
