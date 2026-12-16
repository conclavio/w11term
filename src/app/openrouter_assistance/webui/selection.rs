//! Inspect every checked message, including selections hidden by find and paging.
use super::*;

#[derive(Clone, Copy)]
pub enum Edit {
    Review,
    Back,
    Page(usize),
    Remove(usize),
    Whole(usize),
    Clear,
}

impl Reader {
    fn checked(&self, page: usize) -> impl Iterator<Item = usize> + '_ {
        self.messages
            .iter()
            .enumerate()
            .filter_map(|(i, m)| m.included().then_some(i))
            .skip(page * Self::PER_PAGE)
            .take(Self::PER_PAGE)
    }

    pub(super) fn review_checked(&mut self, ticket: &Arc<()>, edit: Edit) {
        if !Arc::ptr_eq(ticket, &self.ticket) {
            return;
        }
        let count = self.selection().0;
        match (self.review_page, edit) {
            (None, Edit::Review) if count > 0 => self.review_page = Some(0),
            (Some(_), Edit::Back) => self.review_page = None,
            (Some(_), Edit::Page(page)) if page < count.div_ceil(Self::PER_PAGE) => {
                self.review_page = Some(page);
            }
            (Some(page), Edit::Remove(index)) if self.checked(page).any(|i| i == index) => {
                self.messages[index].quote = Quote::Omit;
                self.review_page = (count > 1).then(|| page.min((count - 2) / Self::PER_PAGE));
            }
            (Some(page), Edit::Whole(index)) if self.checked(page).any(|i| i == index) => {
                self.messages[index].quote = Quote::Whole;
            }
            (Some(_), Edit::Clear) => {
                for item in &mut self.messages {
                    item.quote = Quote::Omit;
                }
                self.review_page = None;
            }
            _ => return,
        }
        // Discard callbacks from controls replaced by this change of view.
        self.ticket = Arc::new(());
    }

    pub(super) fn selection_header(
        &self,
        id: TabId,
        count: usize,
        bytes: usize,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let (edit, name, caption, glyph, hidden) = if let Some(page) = self.review_page {
            (
                Edit::Back,
                "Back to chat messages",
                "Back to messages".into(),
                "\u{e72b}",
                count - self.checked(page).count(),
            )
        } else {
            let visible = self.messages[self.visible()]
                .iter()
                .filter(|m| m.included())
                .count();
            (
                Edit::Review,
                "Review checked messages",
                format!("{count} of {} selected", self.messages.len()),
                "\u{e8fd}",
                count - visible,
            )
        };
        let mut info = format!("{bytes} of {} bytes", openrouter::MAX_INPUT);
        if hidden > 0 {
            let _ = write!(info, " · {hidden} selected outside this view");
        }
        info.push_str(if count == 0 {
            " · Check at least one message."
        } else if bytes > openrouter::MAX_INPUT {
            " · Remove messages to fit the 256 KiB limit."
        } else if self.review_page.is_none() {
            " · Up to two recent messages are checked initially."
        } else {
            " · Plain text in conversation order"
        });
        let ticket = self.ticket.clone();
        Grid::new()
            .columns([GridLength::Auto, GridLength::STAR])
            .column_spacing(8.0)
            .children((
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name(name)
                    .is_enabled(count != 0)
                    .on_click(
                        ctx.callback(move |_| event(id, Action::Selection(ticket.clone(), edit))),
                    )
                    .content(
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(6.0)
                            .children((
                                FontIcon::new()
                                    .glyph(glyph)
                                    .tooltip_with(title_tools::below(name)),
                                TextBlock::new().text(caption),
                            )),
                    ),
                TextBlock::new()
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Center)
                    .font_size(12.0)
                    .text(info)
                    .text_wrapping(TextWrapping::Wrap),
            ))
    }

    pub(super) fn selection_fields(
        &self,
        page: usize,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        fields: &mut Vec<KeyedView>,
    ) {
        let click = |edit| {
            let ticket = self.ticket.clone();
            ctx.callback(move |_| event(id, Action::Selection(ticket.clone(), edit)))
        };
        let tool = |name: &str, glyph: &str, edit, enabled| {
            title_tools::button(name)
                .is_enabled(enabled)
                .on_click(click(edit))
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(name)),
                )
        };
        let count = self.selection().0;
        let pages = count.div_ceil(Self::PER_PAGE);
        let mut actions = vec![KeyedView::new(
            "heading",
            TextBlock::new()
                .vertical_alignment(VerticalAlignment::Center)
                .text(if pages > 1 {
                    format!("Selected · Page {} of {pages}", page + 1)
                } else {
                    format!("{count} selected")
                }),
        )];
        if pages > 1 {
            actions.extend([
                KeyedView::new(
                    "previous",
                    tool(
                        "Previous checked messages",
                        "\u{e76b}",
                        Edit::Page(page.saturating_sub(1)),
                        page > 0,
                    ),
                ),
                KeyedView::new(
                    "next",
                    tool(
                        "Next checked messages",
                        "\u{e76c}",
                        Edit::Page(page + 1),
                        page + 1 < pages,
                    ),
                ),
            ]);
        }
        actions.push(KeyedView::new(
            "clear",
            Button::new()
                .style(ButtonStyle::Subtle)
                .automation_name("Clear all checked messages")
                .on_click(click(Edit::Clear))
                .content("Clear selection"),
        ));
        fields.push(KeyedView::new(
            "selection-tools",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .keyed_children(actions),
        ));
        for i in self.checked(page) {
            let item = &self.messages[i];
            let name = format!("Remove chat message {} from selection", i + 1);
            fields.push(KeyedView::new(
                format!("checked-{i}"),
                Border::new()
                    .padding(12.0)
                    .background(Color::rgb(35, 37, 41))
                    .content(
                        StackPanel::new().spacing(6.0).children((
                            Grid::new()
                                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                                .children((
                                    TextBlock::new()
                                        .vertical_alignment(VerticalAlignment::Center)
                                        .text(item.caption(i))
                                        .text_wrapping(TextWrapping::Wrap),
                                    if matches!(item.quote, Quote::Excerpt(_)) {
                                        Border::new().grid_column(1).content(tool(
                                            &format!("Use whole chat message {}", i + 1),
                                            "\u{e8a5}",
                                            Edit::Whole(i),
                                            true,
                                        ))
                                    } else {
                                        View::empty()
                                    },
                                    Border::new().grid_column(2).content(tool(
                                        &name,
                                        "\u{e711}",
                                        Edit::Remove(i),
                                        true,
                                    )),
                                )),
                            ScrollViewer::new().max_height(180.0).content(
                                TextBlock::new()
                                    .is_text_selection_enabled(true)
                                    .text(w11term::diagnostic_text::approval_multiline_text(
                                        item.body(),
                                    ))
                                    .text_wrapping(TextWrapping::Wrap),
                            ),
                        )),
                    ),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_pages_keep_order_and_ignore_stale_controls() {
        let mut reader = Reader::new(
            "sample".into(),
            Chat {
                messages: (0..27)
                    .map(|i| api::Message {
                        user: true,
                        text: format!("entry {i}"),
                    })
                    .collect(),
                omitted: false,
            },
        );
        for (i, item) in reader.messages.iter_mut().enumerate() {
            item.quote = if i % 2 == 0 {
                Quote::Whole
            } else {
                Quote::Omit
            };
        }
        reader.find_message(find::Edit::Text("entry 3".into()));
        let edit = |r: &mut Reader, change| r.review_checked(&r.ticket.clone(), change);
        edit(&mut reader, Edit::Review);
        assert_eq!(
            reader.checked(0).collect::<Vec<_>>(),
            (0..24).step_by(2).collect::<Vec<_>>()
        );
        let old = reader.ticket.clone();
        edit(&mut reader, Edit::Page(1));
        reader.review_checked(&old, Edit::Clear);
        edit(&mut reader, Edit::Remove(2));
        assert_eq!(reader.checked(1).collect::<Vec<_>>(), [24, 26]);
        edit(&mut reader, Edit::Remove(24));
        assert_eq!(reader.review_page, Some(1));
        edit(&mut reader, Edit::Remove(26));
        assert_eq!(reader.review_page, Some(0));
        assert_eq!(reader.selection().0, 12);
        edit(&mut reader, Edit::Clear);
        assert!(reader.review_page.is_none() && reader.quoted().is_none());
        assert_eq!(reader.visible(), 3..4);
    }
}
