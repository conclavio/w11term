use super::*;
use std::fmt::Write as _;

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
    Review(Option<openrouter_assistance::FollowUpTarget>),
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
    pub(super) fn back(&self) -> HistoryAction {
        HistoryAction::Browse(Action(self.token.clone(), Choice::Back))
    }

    fn page_label(&self) -> String {
        let first = self.page * PAGE_SIZE;
        format!(
            "Matching lines {}–{} of {}",
            first + 1,
            first + self.rows.len(),
            self.lines
        )
    }

    // Use the exact bounded row previews that are on screen. Neither the
    // original output nor the potentially sensitive query is needed here.
    fn excerpt(&self, status: &str) -> Option<Excerpt> {
        let mut text = format!(
            "Completed command · {status}\n{}\nFiltered output excerpts with original line numbers. Other lines are omitted. Whitespace is condensed, backslashes are escaped and ellipses may mark shortened text.",
            self.page_label()
        );
        for row in &self.rows {
            let _ = write!(text, "\n{}: {}", row.line, row.excerpt);
        }
        (text.len() <= w11term::openrouter::MAX_INPUT).then(|| Excerpt {
            text,
            focus: None,
            offsets: self
                .rows
                .iter()
                .map(|row| (row.line, row.range.start))
                .collect(),
        })
    }

    pub(super) fn review_button(
        &self,
        pane: u64,
        busy: bool,
        target: Option<openrouter_assistance::FollowUpTarget>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let (name, glyph) = if target.is_some() {
            (
                "Attach this page of matches to OpenRouter follow-up…",
                "\u{e723}",
            )
        } else {
            ("Explain this page of matches with OpenRouter…", "\u{e897}")
        };
        let token = self.token.clone();
        title_tools::button(name)
            .width(32.0)
            .height(32.0)
            .is_enabled(!busy)
            .on_click(ctx.callback(move |_| {
                Message::History(super::Action::InPane(
                    pane,
                    HistoryAction::Browse(Action(token.clone(), Choice::Review(target))),
                ))
            }))
            .content(FontIcon::new().glyph(glyph))
            .tooltip_with(title_tools::below(name))
    }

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
                    .text(self.page_label()),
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
        if !Arc::ptr_eq(&browser.token, &token) {
            return;
        }
        // A command can expire while its list is open. Dismissing that
        // exact list never needs to read the capture again.
        if let Choice::Back = choice {
            if let Page::CommandHistory(page) = &mut self.tabs.get_mut(id).unwrap().page {
                page.stepping = None;
                page.browser = None;
            }
            return;
        }
        if !page.shows_command(page.pane, link)
            || !self
                .review_history_frame(page.pane)
                .is_some_and(|frame| frame.has_command(link))
        {
            return;
        }
        if let Choice::Review(target) = choice {
            if page.stepping.is_some() || self.picker.is_some() {
                return;
            }
            let pane = page.pane;
            let Some(frame) = self.review_history_frame(pane) else {
                return;
            };
            let Some(entry) = frame
                .command_for_link(link)
                .filter(|entry| page.search.includes(&frame, entry, page.status))
            else {
                return;
            };
            let Some(text) = browser.excerpt(&command_status(entry)) else {
                return;
            };
            if let Some(target) = target {
                if self
                    .history_attachment(page)
                    .is_some_and(|(current, _, _)| current == target)
                {
                    self.attach_to_follow_up(target, entry, Some(text), ctx);
                }
            } else {
                self.review_command_output(
                    openrouter_assistance::CommandStart::History(id),
                    (pane, link.generation),
                    text,
                    entry,
                    ctx,
                );
            }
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
        if let Choice::Jump(index) = choice
            && page.stepping.is_none()
            && let Some(browser) = &page.browser
            && let Some(hit) = browser.hit(index)
        {
            page.jump_to_output_match(link, hit, browser.from_window);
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
    fn analysis_uses_only_numbered_previews_from_the_shown_page() {
        let mut text = "do not include this\n".to_owned();
        for n in 1..=35 {
            text.push_str(&format!("private secret {n}\r\nrow {n} MATCH MATCH\n"));
        }
        let start = text.find("MATCH").unwrap();
        let offer = matching_lines::Offer {
            query: "MaTcH".into(),
            range: start..start + 5,
        };
        let page = scan(&text, LINK, offer, Some(1), false, || false).unwrap();
        let draft = page.excerpt("exit 17").unwrap().text;
        assert!(draft.starts_with("Completed command · exit 17\nMatching lines 33–35 of 35\n"));
        assert!(
            draft.ends_with(
                "\n67: row 33 MATCH MATCH\n69: row 34 MATCH MATCH\n71: row 35 MATCH MATCH"
            )
        );
        assert_eq!(draft.lines().count(), 6);
        assert!(!draft.contains("secret") && !draft.contains("MaTcH") && !draft.contains("row 32"));
    }

    #[test]
    fn filtered_evidence_keeps_late_unicode_hits_and_never_expands_hidden_text() {
        let text = format!(
            "secret {}雪\u{202e} {}hidden\n",
            "🌿".repeat(80),
            "x".repeat(160)
        )
        .repeat(PAGE_SIZE);
        let start = text.find('雪').unwrap();
        let offer = matching_lines::Offer {
            query: "雪".into(),
            range: start..start + 3,
        };
        let page = scan(&text, LINK, offer, None, false, || false).unwrap();
        let draft = page.excerpt("status unknown").unwrap().text;
        assert!(draft.len() < w11term::openrouter::MAX_INPUT);
        assert_eq!(draft.matches('雪').count(), PAGE_SIZE);
        assert!(
            !draft.contains("secret") && !draft.contains("hidden") && !draft.contains('\u{202e}')
        );
    }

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
