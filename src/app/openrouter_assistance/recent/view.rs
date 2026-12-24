use super::*;

impl Panel {
    fn event(&self, id: TabId, change: Change) -> impl Fn(()) -> Message + use<> {
        let ticket = self.ticket.clone();
        move |_| message(Action::Recent(id, ticket.clone(), change.clone()))
    }

    pub(in crate::app::openrouter_assistance) fn view(
        &self,
        page: &PageState,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let button = |label: &str, change| {
            Button::new()
                .on_click(ctx.callback(self.event(id, change)))
                .content(label)
        };
        let mut fields = Vec::new();
        let back = match &self.detail {
            Detail::List => {
                let input = self.input.clone();
                fields.push(line("scope", "This tab keeps up to eight conversations. Search covers sent messages only. Opening a conversation requires a new review before sending."));
                fields.push(KeyedView::new(
                    "search",
                    TextBox::new()
                        .automation_name("Search recent analyses")
                        .placeholder_text(
                            "Find a phrase in input, questions, attachments or replies",
                        )
                        .text(&self.query)
                        .on_text_changed(ctx.callback(move |text| {
                            message(Action::Recent(id, input.clone(), Change::Filter(text)))
                        })),
                ));
                for entry in page.recent.iter().filter(|item| self.visible(item.id)) {
                    fields.push(KeyedView::new(
                        format!("recent-{}", entry.id),
                        self.row(entry, id, ctx),
                    ));
                }
                if !self.filtered() {
                    fields.push(KeyedView::new(
                        "clear",
                        button("Clear recent analyses", Change::Remove(None)),
                    ));
                } else if self.results.is_empty() {
                    fields.push(line(
                        "empty",
                        self.error
                            .unwrap_or("No matching messages in recent analyses."),
                    ));
                }
                button("Back to analysis", Change::Close)
            }
            Detail::Interrupted(key, cache) => {
                if let Some(entry) = page.item(*key)
                    && let Some(partial) = self.interrupted(entry)
                {
                    fields.push(line("summary", format!("#{key}  {}", entry.title())));
                    fields.push(KeyedView::new(
                        "position",
                        self.navigation(id, ctx, entry, None),
                    ));
                    fields.push(line("reason", &partial.reason));
                    fields.push(KeyedView::new(
                        "resume",
                        button("Open draft", Change::Resume(*key)),
                    ));
                    fields.push(answer(cache, &partial.text));
                }
                button("Back to recent analyses", Change::List)
            }
            Detail::Preview(key, index, cache) => {
                if let Some(entry) = page.item(*key)
                    && let Some(turn) = entry.turns.get(*index)
                {
                    fields.push(line("summary", format!("#{key}  {}", entry.title())));
                    fields.push(KeyedView::new(
                        "position",
                        self.navigation(id, ctx, entry, Some(*index)),
                    ));
                    if let Some(row) = self.results.get(key).filter(|row| row.index == *index) {
                        if row.reply_match.is_some() && page.quote_target().is_some() {
                            fields.push(KeyedView::new(
                                "match",
                                Grid::new()
                                    .columns([GridLength::STAR, GridLength::Auto])
                                    .column_spacing(8.0)
                                    .children((
                                        TextBlock::new()
                                            .text(&row.snippet)
                                            .vertical_alignment(VerticalAlignment::Center)
                                            .text_wrapping(TextWrapping::Wrap),
                                        Button::new()
                                            .grid_column(1)
                                            .automation_name("Quote matching lines")
                                            .style(ButtonStyle::Subtle)
                                            .on_click(ctx.callback(self.event(id, Change::QuoteMatch(*key))))
                                            .content(TextBlock::new().text("Quote matching lines").tooltip_with(
                                                title_tools::below("Attach the matching part of this reply with up to two lines on either side."),
                                            )),
                                    )),
                            ));
                        } else {
                            fields.push(line("match", &row.snippet));
                        }
                    }
                    let quote = if let Some(target) = page.quote_target() {
                        let label = format!("Attach recent reply to {target}");
                        title_tools::button(&label)
                            .on_click(ctx.callback(self.event(id, Change::Attach(*key))))
                            .content(
                                FontIcon::new()
                                    .glyph("\u{e723}")
                                    .tooltip_with(title_tools::below(label)),
                            )
                    } else {
                        View::empty()
                    };
                    fields.push(KeyedView::new(
                        "resume",
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(6.0)
                            .children((button("Open conversation", Change::Resume(*key)), quote)),
                    ));
                    if !turn.question.is_empty() {
                        fields.push(line("question", display_safe(&turn.question)));
                    }
                    fields.push(answer(cache, &turn.reply.text));
                    fields.push(KeyedView::new("usage", billing::usage_view(&turn.reply)));
                }
                button("Back to recent analyses", Change::List)
            }
            Detail::Remove(target) => {
                let question = match target.and_then(|key| page.item(key)) {
                    Some(entry) => format!(
                        "Remove “{}” and any unsent draft from this tab?",
                        entry.title()
                    ),
                    None => "Clear all recent analyses and their unsent drafts from this tab?"
                        .to_owned(),
                };
                fields.push(line("prompt", question));
                fields.push(line(
                    "keep",
                    "Your open conversation and saved copies stay in place.",
                ));
                fields.push(KeyedView::new(
                    "choices",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            button("Cancel", Change::List),
                            button(
                                if target.is_some() {
                                    "Remove analysis"
                                } else {
                                    "Clear all"
                                },
                                Change::Confirm(*target),
                            ),
                        )),
                ));
                button("Back to analysis", Change::Close)
            }
        };
        Grid::new()
            .margin(16.0)
            .max_width(900.0)
            .row_spacing(12.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(10.0)
                    .children((
                        TextBlock::new()
                            .font_size(22.0)
                            .text("Recent analyses")
                            .text_wrapping(TextWrapping::Wrap),
                        StackPanel::new().grid_column(1).children((back,)),
                    )),
                ScrollViewer::new()
                    .grid_row(1)
                    .content(StackPanel::new().spacing(10.0).keyed_children(fields)),
            ))
    }

    fn navigation(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        entry: &Analysis,
        index: Option<usize>,
    ) -> View {
        let count = entry.turns.len();
        let pages = count + usize::from(self.interrupted(entry).is_some());
        let position = index.unwrap_or(count);
        let step = |label: &str, glyph: &str, later: bool| {
            title_tools::button(label)
                .is_enabled(if later {
                    position + 1 < pages
                } else {
                    position > 0
                })
                .on_click(ctx.callback(self.event(id, Change::Step(later))))
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(label)),
                )
        };
        let label = if let Some(index) = index {
            let reply = &entry.turns[index].reply;
            let mut label = format!("Reply {} of {count}", index + 1);
            if let Some(model) = &reply.model {
                label.push_str(&format!(" · {}", approval_text_preview(model, 80)));
            }
            if reply.truncated {
                label.push_str(" · Incomplete");
            }
            label
        } else {
            "Interrupted reply · Local preview only".into()
        };
        let controls = if pages > 1 {
            StackPanel::new()
                .grid_column(1)
                .orientation(Orientation::Horizontal)
                .children((
                    step("Previous recent reply", "\u{e76b}", false),
                    step("Next recent reply", "\u{e76c}", true),
                ))
        } else {
            View::empty()
        };
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                TextBlock::new()
                    .text(label)
                    .vertical_alignment(VerticalAlignment::Center)
                    .text_wrapping(TextWrapping::Wrap),
                controls,
            ))
    }

    fn row(&self, item: &Analysis, id: TabId, ctx: &ViewContext<TerminalApp>) -> View {
        let key = item.id;
        let found = self.results.get(&key);
        let preview = if found.is_some() {
            format!("Preview matching reply #{key}")
        } else if self.interrupted(item).is_some() {
            format!("Preview interrupted reply #{key}")
        } else {
            format!("Preview latest answer #{key}")
        };
        let remove = format!("Remove recent analysis #{}", key);
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .column_spacing(6.0)
            .children((
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name(match found {
                        Some(row) => format!("{}  ·  {}", item.label(), row.snippet),
                        None => item.label(),
                    })
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Left)
                    .on_click(ctx.callback(self.event(id, Change::Resume(key))))
                    .content(
                        StackPanel::new().spacing(3.0).children((
                            TextBlock::new()
                                .text(format!("#{}  {}", key, item.title()))
                                .font_weight(FontWeight::SEMI_BOLD)
                                .text_wrapping(TextWrapping::Wrap),
                            TextBlock::new()
                                .text(item.details())
                                .font_size(12.0)
                                .foreground(Color::rgb(188, 192, 198))
                                .text_wrapping(TextWrapping::Wrap),
                            if let Some(row) = found {
                                TextBlock::new()
                                    .text(&row.snippet)
                                    .foreground(Color::rgb(121, 207, 255))
                                    .text_wrapping(TextWrapping::Wrap)
                                    .into()
                            } else {
                                View::empty()
                            },
                        )),
                    ),
                if item.turns.is_empty() && self.interrupted(item).is_none() {
                    View::empty()
                } else {
                    title_tools::button(&preview)
                        .grid_column(1)
                        .on_click(ctx.callback(self.event(id, Change::Preview(key))))
                        .content(
                            FontIcon::new()
                                .glyph("\u{e890}")
                                .tooltip_with(title_tools::below(preview)),
                        )
                },
                title_tools::button(&remove)
                    .grid_column(2)
                    .on_click(ctx.callback(self.event(id, Change::Remove(Some(key)))))
                    .content(
                        FontIcon::new()
                            .glyph("\u{e74d}")
                            .tooltip_with(title_tools::below(remove)),
                    ),
            ))
    }
}

fn answer(cache: &std::cell::OnceCell<View>, text: &str) -> KeyedView {
    KeyedView::new(
        "answer",
        Border::new()
            .padding(Thickness::uniform(14.0))
            .background(Color::rgb(35, 37, 41))
            .content(cache.get_or_init(|| read_only_answer(text)).clone()),
    )
}
