use super::*;

pub(in crate::app) fn single_line_hit(output: &str, hit: &Range<usize>) -> bool {
    output
        .get(hit.clone())
        .is_some_and(|matched| !matched.is_empty() && !matched.contains(['\r', '\n']))
}

// Read the retained line, including its original spacing. The excerpt can be
// escaped or clipped and the preview may start partway through a long line.
pub(super) fn matching_line(output: &str, hit: Range<usize>) -> Option<&str> {
    if !single_line_hit(output, &hit) {
        return None;
    }
    let start = output[..hit.start].rfind(['\r', '\n']).map_or(0, |i| i + 1);
    let end = output[hit.end..]
        .find(['\r', '\n'])
        .map_or(output.len(), |i| hit.end + i);
    Some(&output[start..end])
}

// Dense queries can match every byte in a capture. Count in the worker and
// retain just the neighbors, not a list proportional to the output size.
pub(in crate::app) fn adjacent(
    output: &str,
    query: &str,
    current: Range<usize>,
    previous: bool,
    cancelled: impl Fn() -> bool,
) -> Option<OutputHit> {
    if query.is_empty() {
        return None;
    }
    let matcher = output_matcher(query)?;
    let mut first = None;
    let mut last = None;
    let mut chosen = None;
    let mut total: usize = 0;
    let mut index = None;
    for hit in matcher.find_iter(output) {
        if total.is_multiple_of(1024) && cancelled() {
            return None;
        }
        total += 1;
        first.get_or_insert(hit.range());
        if hit.range() == current {
            index = Some(total);
            if previous {
                chosen = last.clone();
            }
        } else if !previous && index.is_some() && chosen.is_none() {
            chosen = Some(hit.range());
        }
        last = Some(hit.range());
    }
    let index = index?;
    let (range, position) = if previous {
        (chosen.or(last)?, if index == 1 { total } else { index - 1 })
    } else {
        (
            chosen.or(first)?,
            if index == total { 1 } else { index + 1 },
        )
    };
    Some(OutputHit {
        range,
        position: Some((position, total)),
    })
}

pub enum Request {
    Step(bool),
    Lines(Box<matching_lines::Offer>, matching_lines::Destination),
    Browse(Box<matching_lines::Offer>, Option<usize>),
}

pub enum PreviewResult {
    Moved(Option<OutputHit>),
    Browser(Option<Box<browser::Browser>>),
    Lines(matching_lines::Destination, Option<matching_lines::Lines>),
    Busy,
}

pub(super) struct Step {
    pub(super) link: CommandLink,
    request: Arc<()>,
    from_window: bool,
    task: ComponentTask,
}

impl Drop for Step {
    fn drop(&mut self) {
        self.task.cancel();
    }
}

impl HistoryPage {
    // The same command can match both searches. Local output matches take
    // precedence without changing the saved window search.
    fn output_query(&self, frame: &Snapshot, link: CommandLink) -> Option<(&str, bool)> {
        if self.search.output_match(frame, link.id).is_some() {
            Some((self.search.terms().text, false))
        } else {
            let saved = self.window_search.as_ref()?;
            Some((saved.output_terms(self.pane, link)?, true))
        }
    }

    pub(super) fn preview_hit(
        &self,
        frame: &Snapshot,
        entry: &CompletedCommand,
    ) -> Option<&OutputHit> {
        let (link, hit) = self.output_hit.as_ref()?;
        (link.generation == frame.connection_generation && link.id == entry.id).then_some(hit)
    }
}

impl TerminalApp {
    pub(super) fn history_output_controls(
        &self,
        page: &HistoryPage,
        frame: &Snapshot,
        entry: &CompletedCommand,
        range: &Range<usize>,
        ctx: &ViewContext<Self>,
    ) -> View {
        let Ok(text) = &entry.output else {
            return View::empty();
        };
        let link = CommandLink {
            generation: frame.connection_generation,
            id: entry.id,
        };
        let pane = page.pane;
        let appearance = self.appearance.read().unwrap();
        let step = |label: &'static str, glyph: &'static str, key: KeyAction| {
            let previous = key == KeyAction::FindPrevious;
            let tip = appearance
                .shortcuts
                .get(key.binding())
                .map_or_else(|| label.to_owned(), |chord| format!("{label} · {chord}"));
            title_tools::button(label)
                .grid_column(if previous { 0 } else { 1 })
                .is_enabled(page.stepping.is_none())
                .on_click(ctx.callback(move |_| {
                    Message::History(Action::InPane(
                        pane,
                        HistoryAction::Preview(link, Request::Step(previous)),
                    ))
                }))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(tip))
        };
        let count = page
            .preview_hit(frame, entry)
            .and_then(|hit| hit.position)
            .map_or_else(String::new, |(index, total)| format!(" {index} of {total}"));
        let copy = CopyPart::MatchingLine {
            start: range.start,
            end: range.end,
        };
        let can_copy = page.stepping.is_none() && single_line_hit(text, range);
        let offer = page
            .output_query(frame, link)
            .filter(|_| can_copy)
            .map(|(query, _)| {
                Box::new(matching_lines::Offer {
                    query: query.to_owned(),
                    range: range.clone(),
                })
            });
        Grid::new()
            .columns([
                GridLength::Auto,
                GridLength::Auto,
                GridLength::STAR,
                GridLength::Auto,
            ])
            .column_spacing(4.0)
            .children((
                step("Previous output match", "\u{e70e}", KeyAction::FindPrevious),
                step("Next output match", "\u{e70d}", KeyAction::FindNext),
                TextBlock::new()
                    .grid_column(2)
                    .vertical_alignment(VerticalAlignment::Center)
                    .text(format!(
                        "Output match{count} · {}",
                        output_excerpt(text, range)
                    ))
                    .text_trimming(TextTrimming::CharacterEllipsis),
                StackPanel::new()
                    .grid_column(3)
                    .orientation(Orientation::Horizontal)
                    .children((
                        title_tools::button("Copy matching output line")
                            .is_enabled(can_copy)
                            .on_click(ctx.callback(move |_| {
                                Message::History(Action::InPane(
                                    pane,
                                    HistoryAction::Copy(link.generation, link.id, copy),
                                ))
                            }))
                            .content(FontIcon::new().glyph("\u{e8c8}"))
                            .tooltip_with(title_tools::below("Copy matching output line")),
                        View::component::<CommandMenuButton>(CommandMenu {
                            kind: MenuKind::MatchingLines(offer),
                            pane,
                            link,
                            sender: ctx.sender(),
                        }),
                    )),
            ))
    }

    pub(in crate::app) fn request_history_preview(
        &mut self,
        id: TabId,
        expected: Option<CommandLink>,
        operation: Request,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.is_some() || self.tabs.active_id() != Some(id) {
            return;
        }
        let Some(Page::CommandHistory(page)) = self.tabs.get(id).map(|tab| &tab.page) else {
            return;
        };
        let Some((generation, command)) = page.selected else {
            return;
        };
        let link = CommandLink {
            generation,
            id: command,
        };
        if expected.is_some_and(|target| target != link)
            || page.stepping.is_some()
            || page.comparison.is_some()
            || page.runs.is_some()
        {
            return;
        }
        let Some(frame) = self.review_history_frame(page.pane) else {
            return;
        };
        let Some(entry) = frame.command_for_link(link).cloned() else {
            return;
        };
        let Some(current) = page.preview_match(&frame, &entry) else {
            return;
        };
        let Some((query, from_window)) = page.output_query(&frame, link) else {
            return;
        };
        if let Request::Lines(offer, _) | Request::Browse(offer, _) = &operation
            && (offer.query != query || offer.range != current)
        {
            return;
        }
        let query = query.to_owned();
        let request = Arc::new(());
        let token = request.clone();
        let ready = move |result| {
            Message::History(Action::PreviewReady {
                page: id,
                link,
                request: token.clone(),
                result,
            })
        };
        let rejected = ready(PreviewResult::Busy);
        let task = ctx.spawn_background_with_rejection(
            move |cancel| {
                let output = entry.output.as_deref().ok();
                let cancelled = || cancel.is_cancelled();
                ready(match operation {
                    Request::Step(previous) => PreviewResult::Moved(
                        output
                            .and_then(|text| adjacent(text, &query, current, previous, cancelled)),
                    ),
                    Request::Lines(_, destination) => PreviewResult::Lines(
                        destination,
                        output.and_then(|text| matching_lines::collect(text, &query, cancelled)),
                    ),
                    Request::Browse(offer, page) => {
                        PreviewResult::Browser(output.and_then(|text| {
                            browser::scan(text, link, *offer, page, from_window, cancelled)
                                .map(Box::new)
                        }))
                    }
                })
            },
            rejected,
        );
        let Page::CommandHistory(page) = &mut self.tabs.get_mut(id).unwrap().page else {
            return;
        };
        page.stepping = Some(Step {
            link,
            request,
            from_window,
            task,
        });
    }

    pub(super) fn finish_history_preview(
        &mut self,
        id: TabId,
        link: CommandLink,
        request: Arc<()>,
        result: PreviewResult,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(Page::CommandHistory(page)) = self.tabs.get(id).map(|tab| &tab.page) else {
            return;
        };
        let pane = page.pane;
        let Some(step) = page
            .stepping
            .as_ref()
            .filter(|step| Arc::ptr_eq(&step.request, &request))
        else {
            return;
        };
        let from_window = step.from_window;
        let retained = self
            .review_history_frame(pane)
            .is_some_and(|frame| frame.has_command(link));
        let Page::CommandHistory(page) = &mut self.tabs.get_mut(id).unwrap().page else {
            return;
        };
        page.stepping = None;
        if !retained || !page.shows_command(pane, link) {
            return;
        }
        let hit = match result {
            PreviewResult::Moved(Some(hit)) => hit,
            PreviewResult::Moved(None) => {
                page.feedback = "Could not move to another match. Try again.".into();
                return;
            }
            PreviewResult::Busy => {
                page.feedback = "Output search is busy. Try again.".into();
                return;
            }
            PreviewResult::Browser(browser) => {
                if let Some(browser) = browser {
                    page.browser = Some(browser);
                    page.feedback.clear();
                } else {
                    page.feedback = "Matching lines unavailable. Try again.".into();
                }
                return;
            }
            PreviewResult::Lines(destination, lines) => {
                if self.tabs.active_id() == Some(id) && self.picker.is_none() {
                    self.deliver_history_lines(id, pane, link, destination, lines, ctx);
                }
                return;
            }
        };
        page.jump_to_output_match(link, hit, from_window);
    }
}

impl HistoryPage {
    pub(super) fn jump_to_output_match(
        &mut self,
        link: CommandLink,
        hit: OutputHit,
        from_window: bool,
    ) {
        if from_window && let Some(saved) = &mut self.window_search {
            saved.remember_hit(self.pane, link, &hit);
        }
        self.output_hit = Some((link, Box::new(hit)));
        self.output_page = None;
        self.browser = None;
        self.feedback.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_the_whole_original_line_without_its_terminator_or_neighboring_lines() {
        let long = format!("\t{} 雪 \t tail  ", "a".repeat(10_000));
        for separator in ["\r\n", "\n", "\r"] {
            let text = format!("first{separator}{long}{separator}last");
            let start = text.find('雪').unwrap();
            assert_eq!(matching_line(&text, start..start + 3), Some(long.as_str()));
            assert_eq!(matching_line(&text, 0..5), Some("first"));
            assert_eq!(
                matching_line(&text, text.len() - 4..text.len()),
                Some("last")
            );
        }
    }

    #[test]
    fn skips_empty_invalid_and_multiline_copy_targets() {
        for range in [0..0, 0..1, 0..99, 0..6, 3..5] {
            assert_eq!(matching_line("雪\r\nabc", range), None);
        }
    }

    #[test]
    fn steps_literal_unicode_matches_with_wraparound_and_original_byte_offsets() {
        let text = "雪 Ä. aX ä. Ä.";
        let first = text.find("Ä.").unwrap();
        let second = text.find("ä.").unwrap();
        let last = text.rfind("Ä.").unwrap();
        for (start, previous, end, number) in [
            (first, false, second, 2),
            (last, false, first, 1),
            (first, true, last, 3),
            (second, true, first, 1),
        ] {
            let hit = adjacent(text, "ä.", start..start + 3, previous, || false).unwrap();
            assert_eq!(hit.range, end..end + 3);
            assert_eq!(hit.position, Some((number, 3)));
        }
    }

    #[test]
    fn refuses_stale_or_cancelled_hits_and_handles_a_single_match() {
        assert!(adjacent("ababa", "aba", 2..5, false, || false).is_none());
        assert!(adjacent("aa", "a", 0..1, false, || true).is_none());
        let hit = adjacent("aaa", "aa", 0..2, true, || false).unwrap();
        assert_eq!(hit.position, Some((1, 1)));
        assert_eq!(hit.range, 0..2);
    }
}
