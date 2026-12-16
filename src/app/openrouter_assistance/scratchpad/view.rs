use super::*;

impl State {
    // Pin the review below the scrolling response. Run and Cancel never
    // replace the Markdown document or lose the reader's place.
    pub(in crate::app::openrouter_assistance) fn with_bar(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        body: View,
        page: &PageState,
    ) -> View {
        let button = |label: &'static str, enabled: bool, f: Box<dyn Fn() -> Edit>| {
            Button::new()
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| event(id, f())))
                .content(label)
        };
        let bar = if let Some(review) = &self.draft {
            let check = ReviewedCheck::validate(&review.command);
            let editor = review.ticket.clone();
            let run = review.ticket.clone();
            let command = review.command.clone();
            let cancel = review.ticket.clone();
            StackPanel::new().spacing(6.0).children((
                TextBlock::new().font_weight(FontWeight::SEMI_BOLD)
                    .text(format!("Run on {} · Separate SSH channel", review.target.label))
                    .text_wrapping(TextWrapping::Wrap)
                    .tooltip_with(title_tools::below(review.target.fingerprint.clone())),
                TextBlock::new().font_size(12.0).text_wrapping(TextWrapping::Wrap)
                    .text("Review the entire command. It runs in a fresh shell with no input. The limit applies to each stream. Collection stops after 180 seconds."),
                page.input_limit_control(id, ctx, true),
                TextBox::new().automation_name("Scratchpad command")
                    .placeholder_text("Enter a noninteractive shell command")
                    .accepts_return(true).text_wrapping(TextWrapping::Wrap)
                    .max_height(112.0)
                    .text(review.command.replace('\n', "\r"))
                    .on_text_changed(ctx.callback(move |text| event(id, Edit::Command(editor.clone(), text)))),
                StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                    button("Cancel", true, Box::new(move || Edit::Cancel(cancel.clone()))),
                    button("Run on SSH", check.is_ok(), Box::new(move || Edit::Run(run.clone(), command.clone()))),
                )),
                if let Err(reason) = check && !review.command.is_empty() {
                    TextBlock::new().text_wrapping(TextWrapping::Wrap).text(reason.to_string()).into()
                } else { View::empty() },
            ))
        } else if let Some(running) = &self.running {
            running.view(id, ctx)
        } else if let Some(notice) = &self.notice {
            let dismiss = notice.ticket.clone();
            let view = notice.ticket.clone();
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(8.0)
                .children((
                    TextBlock::new()
                        .text(&notice.message)
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    if notice.anchor.is_some() {
                        Button::new()
                            .grid_column(1)
                            .is_enabled(page.pending.is_none())
                            .on_click(
                                ctx.callback(move |_| event(id, Edit::ViewResult(view.clone()))),
                            )
                            .content("View result")
                    } else {
                        View::empty()
                    },
                    title_tools::button("Dismiss scratchpad message")
                        .grid_column(2)
                        .on_click(ctx.callback(move |_| event(id, Edit::Dismiss(dismiss.clone()))))
                        .content(FontIcon::new().glyph("\u{e711}")),
                ))
        } else {
            View::empty()
        };
        Grid::new()
            .rows([GridLength::STAR, GridLength::Auto])
            .children((
                body,
                if self.busy() || self.notice.is_some() {
                    Border::new()
                        .grid_row(1)
                        .padding(Thickness::uniform(12.0))
                        .background(Color::rgb(38, 42, 47))
                        .content(
                            ScrollViewer::new()
                                .max_height(250.0)
                                .content(StackPanel::new().max_width(900.0).children([bar])),
                        )
                } else {
                    View::empty()
                },
            ))
    }
}

impl PageState {
    pub(in crate::app::openrouter_assistance) fn custom_check_button(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        app: &TerminalApp,
        idle: bool,
    ) -> View {
        let turns = self.turns.len();
        let sequence = self.sequence;
        let Some(source) = self.check_source().filter(|&s| {
            turns > 0
                && app
                    .suggestion_source(Some(s))
                    .is_some_and(|(_, live)| !live.read_only.get())
        }) else {
            return View::empty();
        };
        title_tools::button("New SSH scratchpad check")
            .grid_column(1)
            .is_enabled(idle && !self.redaction_pending())
            .on_click(ctx.callback(move |_| {
                event(
                    id,
                    Edit::Custom {
                        source,
                        sequence,
                        turns,
                    },
                )
            }))
            .content(FontIcon::new().glyph("\u{e756}"))
            .tooltip_with(title_tools::below(
                "Write your own SSH check in the scratchpad",
            ))
    }

    pub(in crate::app::openrouter_assistance) fn scratchpad_fields(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
        fields: &mut Vec<KeyedView>,
    ) {
        let pad = &self.scratchpad;
        let count = pad.results.entries.len();
        if count == 0 {
            return;
        }
        let version = pad.revision.clone();
        let mut parts = vec![KeyedView::new(
            "header",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(10.0)
                .children((
                    TextBlock::new()
                        .font_size(18.0)
                        .font_weight(FontWeight::SEMI_BOLD)
                        .text("Scratchpad"),
                    TextBlock::new()
                        .grid_column(1)
                        .vertical_alignment(VerticalAlignment::Center)
                        .text(if count == 1 {
                            "1 result".into()
                        } else {
                            format!("{count} results")
                        }),
                    Button::new()
                        .grid_column(2)
                        .style(ButtonStyle::Subtle)
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| event(id, Edit::Clear(version.clone()))))
                        .content("Clear scratchpad"),
                )),
        )];
        parts.push(line("note", "Edit or uncheck local results before including a copy. After a reply, select a result again to reuse it."));
        for (index, entry) in pad.results.entries.iter().enumerate() {
            let check = entry.ticket.clone();
            let edit = entry.ticket.clone();
            let remove = entry.ticket.clone();
            let find = entry.ticket.clone();
            let recheck = entry.ticket.clone();
            let revision = pad.revision.clone();
            let number = pad.editor_number;
            let n = index + 1;
            let open = pad.editing.as_ref().is_some_and(|t| Arc::ptr_eq(t, &edit));
            let mut row = vec![KeyedView::new(
                "header",
                Grid::new()
                    .columns([
                        GridLength::STAR,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                    ])
                    .column_spacing(6.0)
                    .children((
                        CheckBox::new()
                            .is_enabled(idle)
                            .is_checked(entry.included)
                            .automation_name(format!("Include scratchpad result {n}"))
                            .on_is_checked_changed(ctx.callback(move |checked| {
                                event(id, Edit::Select(check.clone(), checked))
                            }))
                            .content(
                                TextBlock::new()
                                    .text(&entry.label)
                                    .text_trimming(TextTrimming::CharacterEllipsis),
                            ),
                        if open && pad.finder.is_none() {
                            title_tools::button(&format!("Find in scratchpad result {n}"))
                                .grid_column(1)
                                .is_enabled(idle)
                                .on_click(
                                    ctx.callback(move |_| {
                                        event(id, Edit::Find(find.clone(), number))
                                    }),
                                )
                                .content(FontIcon::new().glyph("\u{e721}"))
                                .tooltip_with(title_tools::below(
                                    "Find in this result and attach nearby lines",
                                ))
                        } else {
                            View::empty()
                        },
                        if open
                            && pad.finder.is_none()
                            && entry.can_recheck()
                            && pad.origin.is_some()
                            && self.check_source() == pad.origin
                        {
                            title_tools::button(&format!("Review scratchpad check {n} again"))
                                .grid_column(2)
                                .is_enabled(idle && !self.redaction_pending())
                                .on_click(ctx.callback(move |_| {
                                    event(
                                        id,
                                        Edit::Recheck(recheck.clone(), number, revision.clone()),
                                    )
                                }))
                                .content(FontIcon::new().glyph("\u{e72c}"))
                                .tooltip_with(title_tools::below(
                                    "Review this command again before running a new check",
                                ))
                        } else {
                            View::empty()
                        },
                        Button::new()
                            .grid_column(3)
                            .is_enabled(idle)
                            .automation_name(format!("Edit scratchpad result {n}"))
                            .on_click(ctx.callback(move |_| event(id, Edit::Expand(edit.clone()))))
                            .content(if open { "Collapse" } else { "View and edit" }),
                        title_tools::button(&format!("Remove scratchpad result {n}"))
                            .grid_column(4)
                            .is_enabled(idle)
                            .on_click(
                                ctx.callback(move |_| event(id, Edit::Remove(remove.clone()))),
                            )
                            .content(FontIcon::new().glyph("\u{e74d}"))
                            .tooltip_with(title_tools::below("Remove result")),
                    )),
            )];
            if open {
                let text = entry.ticket.clone();
                row.push(KeyedView::new(
                    format!("editor-{number}"),
                    TextBox::new()
                        .automation_name(format!("Scratchpad result {n}"))
                        .height(180.0)
                        .is_enabled(idle)
                        .accepts_return(true)
                        .text_wrapping(TextWrapping::Wrap)
                        .text(&entry.text)
                        .on_text_changed(
                            ctx.callback(move |s| event(id, Edit::Text(text.clone(), number, s))),
                        ),
                ));
                if let Some(finder) = &pad.finder {
                    row.push(KeyedView::new("match", finder.view(id, ctx, self, idle)));
                }
            }
            let mut anchor = Grid::new();
            if let Some(target) = pad
                .notice
                .as_ref()
                .filter(|notice| Arc::ptr_eq(&notice.ticket, &entry.ticket))
                .and_then(|notice| notice.anchor.as_ref())
            {
                anchor = anchor.element_ref(target);
            }
            parts.push(KeyedView::new(
                format!("check-{n}"),
                anchor.children((StackPanel::new().spacing(6.0).keyed_children(row),)),
            ));
        }
        if let Some(preview) = &pad.comparison {
            parts.push(KeyedView::new(
                "comparison",
                preview.view(self, id, ctx, idle),
            ));
        } else if self.can_attach() {
            let version = pad.revision.clone();
            let (caption, excerpt) = pad.summary(self.input_limit.bytes());
            let compare = pad.revision.clone();
            parts.push(KeyedView::new(
                "size",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        TextBlock::new()
                            .text(caption)
                            .text_wrapping(TextWrapping::Wrap)
                            .vertical_alignment(VerticalAlignment::Center),
                        if pad.results.pair().is_some() {
                            Button::new()
                                .grid_column(1)
                                .automation_name("Compare selected results")
                                .is_enabled(idle)
                                .on_click(
                                    ctx.callback(move |_| {
                                        event(id, Edit::Compare(compare.clone()))
                                    }),
                                )
                                .content("Compare")
                                .tooltip_with(title_tools::below(
                                    "Compare the two selected results locally",
                                ))
                        } else {
                            View::empty()
                        },
                    )),
            ));
            if let Some(excerpt) = excerpt {
                let label = if excerpt {
                    "Include excerpts"
                } else {
                    "Include scratchpad results"
                };
                parts.push(KeyedView::new(
                    "include",
                    Button::new()
                        .is_enabled(idle)
                        .on_click(
                            ctx.callback(move |_| {
                                event(id, Edit::Include(version.clone(), excerpt))
                            }),
                        )
                        .content(label),
                ));
            }
        } else if self.redaction_pending() {
            parts.push(line(
                "redaction",
                "Apply or clear the pending redaction before including scratchpad results.",
            ));
        } else {
            parts.push(line(
                "staged",
                "A separate attachment is already staged. Changes here only affect the next copy.",
            ));
        }
        fields.push(KeyedView::new(
            "scratchpad",
            Border::new()
                .padding(Thickness::uniform(12.0))
                .background(Color::rgb(31, 35, 39))
                .content(StackPanel::new().spacing(6.0).keyed_children(parts)),
        ));
    }
}
