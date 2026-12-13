use super::*;

const PAGE_SIZE: usize = 32;

struct Row {
    line: usize,
    excerpt: String,
    range: Range<usize>,
    position: usize,
}

pub struct Browser {
    token: Arc<()>,
    link: CommandLink,
    offer: matching_lines::Offer,
    from_window: bool,
    page: usize,
    rows: Vec<Row>,
    lines: usize,
    occurrences: usize,
}

#[derive(Clone, Copy)]
enum Choice {
    Jump(usize),
    Page(usize),
    Back,
}

pub struct Action(Arc<()>, Choice);

// Keep only the requested page, even when every byte matches. On first
// opening, roll the page forward until we encounter the selected occurrence.
pub(super) fn scan(
    output: &str,
    link: CommandLink,
    offer: matching_lines::Offer,
    requested: Option<usize>,
    from_window: bool,
    cancelled: impl Fn() -> bool,
) -> Option<Browser> {
    if offer.query.is_empty() || offer.query.contains(['\r', '\n']) {
        return None;
    }
    let pattern = output_matcher(&offer.query)?;
    let mut page = requested;
    let mut rows = Vec::with_capacity(PAGE_SIZE);
    let mut lines = 0;
    let mut occurrences: usize = 0;
    let mut found = false;
    for (index, (offset, line)) in matching_lines::records(output).enumerate() {
        if index.is_multiple_of(1024) && cancelled() {
            return None;
        }
        let mut target = None;
        for hit in pattern.find_iter(line) {
            if occurrences.is_multiple_of(1024) && cancelled() {
                return None;
            }
            occurrences += 1;
            let selected = offer.range == (offset + hit.start()..offset + hit.end());
            if selected {
                found = true;
                page.get_or_insert(lines / PAGE_SIZE);
            }
            if target.is_none() || selected {
                target = Some((hit.range(), occurrences));
            }
        }
        let Some((range, position)) = target else {
            continue;
        };
        let number = lines / PAGE_SIZE;
        if page.is_none_or(|want| want == number) {
            if lines.is_multiple_of(PAGE_SIZE) {
                rows.clear();
            }
            rows.push((index + 1, offset, line, range, position));
        }
        lines += 1;
    }
    if !found || rows.is_empty() {
        return None;
    }
    let rows = rows
        .into_iter()
        .map(|(number, offset, line, range, position)| Row {
            line: number,
            excerpt: output_excerpt(line, &range),
            range: offset + range.start..offset + range.end,
            position,
        })
        .collect();
    Some(Browser {
        token: Arc::new(()),
        link,
        offer,
        from_window,
        page: page?,
        rows,
        lines,
        occurrences,
    })
}

impl Browser {
    pub(super) fn matches(&self, generation: u64, entry: &CompletedCommand) -> bool {
        self.link.generation == generation && self.link.id == entry.id
    }

    fn hit(&self, index: usize) -> Option<OutputHit> {
        let row = self.rows.get(index)?;
        Some(OutputHit {
            range: row.range.clone(),
            position: Some((row.position, self.occurrences)),
        })
    }

    pub(super) fn view(
        &self,
        pane: u64,
        busy: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> (String, View, View) {
        let click = |choice| {
            let token = self.token.clone();
            ctx.callback(move |_| {
                Message::History(super::Action::InPane(
                    pane,
                    HistoryAction::Browse(Action(token.clone(), choice)),
                ))
            })
        };
        let items = self.rows.iter().enumerate().map(|(index, row)| {
            let selected = row.range == self.offer.range;
            let label = format!("Line {} · {}", row.line, row.excerpt);
            KeyedView::new(
                row.line.to_string(),
                Button::new()
                    .style(if selected {
                        ButtonStyle::Accent
                    } else {
                        ButtonStyle::Subtle
                    })
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                    .automation_name(&label)
                    .is_enabled(!busy)
                    .on_click(click(Choice::Jump(index)))
                    .content(
                        TextBlock::new()
                            .text(label)
                            .text_trimming(TextTrimming::CharacterEllipsis),
                    ),
            )
        });
        let body = ScrollViewer::new()
            .grid_row(1)
            .content(StackPanel::new().spacing(2.0).keyed_children(items));
        let page_button = |name: &'static str, glyph: &'static str, page| {
            title_tools::button(name)
                .is_enabled(!busy && page != self.page)
                .on_click(click(Choice::Page(page)))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(name))
        };
        let last = (self.lines - 1) / PAGE_SIZE;
        let first = self.page * PAGE_SIZE;
        let footer = StackPanel::new()
            .grid_row(2)
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .children((
                Button::new()
                    .on_click(click(Choice::Back))
                    .content("Back to output"),
                if last > 0 {
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .children((
                            page_button("First matching lines", "\u{e892}", 0),
                            page_button(
                                "Previous matching lines",
                                "\u{e76b}",
                                self.page.saturating_sub(1),
                            ),
                            page_button(
                                "Next matching lines",
                                "\u{e76c}",
                                (self.page + 1).min(last),
                            ),
                            page_button("Last matching lines", "\u{e893}", last),
                        ))
                } else {
                    View::empty()
                },
                TextBlock::new()
                    .vertical_alignment(VerticalAlignment::Center)
                    .text(format!(
                        "Matching lines {}–{} of {}",
                        first + 1,
                        first + self.rows.len(),
                        self.lines
                    )),
            ));
        (format!("lines/{}", self.page), body, footer)
    }
}

impl TerminalApp {
    pub(super) fn browse_output_matches(
        &mut self,
        id: TabId,
        Action(token, choice): Action,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(Page::CommandHistory(page)) = self.tabs.get(id).map(|t| &t.page) else {
            return;
        };
        let Some(browser) = page.browser.as_ref() else {
            return;
        };
        let link = browser.link;
        if !Arc::ptr_eq(&browser.token, &token)
            || !page.shows_command(page.pane, link)
            || !self
                .history_frame(page.pane)
                .is_some_and(|frame| frame.has_command(link))
        {
            return;
        }
        if let Choice::Page(number) = choice {
            if number <= (browser.lines - 1) / PAGE_SIZE {
                let request =
                    navigation::Request::Browse(Box::new(browser.offer.clone()), Some(number));
                self.request_history_preview(id, Some(link), request, ctx);
            }
            return;
        }
        let Page::CommandHistory(page) = &mut self.tabs.get_mut(id).unwrap().page else {
            return;
        };
        if let Choice::Jump(index) = choice {
            if page.stepping.is_none()
                && let Some(browser) = &page.browser
                && let Some(hit) = browser.hit(index)
            {
                page.jump_to_output_match(link, hit, browser.from_window);
            }
        } else {
            page.stepping = None;
            page.browser = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: CommandLink = CommandLink {
        generation: 4,
        id: 11,
    };

    #[test]
    fn rows_keep_line_numbers_and_occurrence_positions_across_mixed_breaks() {
        let text = "雪\r\nÄ. ä.\r\n\r\nother\rä. last\nÄ. again";
        let at = text.find("ä.").unwrap();
        let offer = matching_lines::Offer {
            query: "ä.".into(),
            range: at..at + 3,
        };
        let found = scan(text, LINK, offer.clone(), None, true, || false).unwrap();
        assert_eq!(
            found.rows.iter().map(|row| row.line).collect::<Vec<_>>(),
            [2, 5, 6]
        );
        assert_eq!(found.hit(0).unwrap().range, offer.range);
        assert_eq!(found.hit(0).unwrap().position, Some((2, 4)));
        let next = found.hit(1).unwrap();
        assert_eq!(next.position, Some((3, 4)));
        assert_eq!(&text[next.range], "ä.");
        assert!(found.hit(3).is_none());
    }

    #[test]
    fn starts_on_the_selected_page_and_keeps_only_the_requested_rows() {
        let text = "x\nignore\n".repeat(40_000);
        let at = text.rfind('x').unwrap();
        let offer = matching_lines::Offer {
            query: "x".into(),
            range: at..at + 1,
        };
        let last = scan(&text, LINK, offer.clone(), None, false, || false).unwrap();
        assert_eq!(last.page, 1249);
        assert_eq!(last.lines, 40_000);
        assert_eq!(last.rows.len(), PAGE_SIZE);
        assert_eq!(last.rows.last().unwrap().line, 79_999);
        let first = scan(&text, LINK, offer.clone(), Some(0), false, || false).unwrap();
        assert_eq!(first.rows[0].line, 1);
        assert_eq!(first.rows[31].line, 63);
        assert_eq!(first.hit(31).unwrap().position, Some((32, 40_000)));
        assert!(scan(&text, LINK, offer.clone(), Some(1250), false, || false).is_none());
        assert!(scan("other", LINK, offer.clone(), None, false, || false).is_none());
        assert!(scan(&text, LINK, offer, None, false, || true).is_none());
    }
}
