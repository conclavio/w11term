//! A short, disposable selection of exact excerpts from one report search.
use super::*;
use std::fmt::Write as _;

const LIMIT: usize = 12;

#[derive(Default)]
pub(super) struct Pins {
    pub(super) hits: Vec<Hit>,
    // Edits to the query don't invalidate the list. Edits to the list do.
    pub(super) revision: Arc<()>,
    pub(super) expanded: bool,
    pub(super) feedback: Option<&'static str>,
}

impl Pins {
    fn existing(&self, report: &TriageReport, hit: Hit) -> Option<Hit> {
        self.hits.iter().copied().find(|old| {
            old.sample() == hit.sample()
                && old.stream() == hit.stream()
                && old.line() == hit.line()
                && old.excerpt(report) == hit.excerpt(report)
        })
    }

    pub(super) fn toggle(&mut self, report: &TriageReport, revision: &Arc<()>, hit: Hit) {
        if !Arc::ptr_eq(revision, &self.revision) {
            return;
        }
        if let Some(old) = self.existing(report, hit) {
            self.remove(revision, old);
        } else if self.hits.len() < LIMIT {
            self.hits.push(hit);
            self.changed();
        }
    }

    pub(super) fn remove(&mut self, revision: &Arc<()>, hit: Hit) {
        if Arc::ptr_eq(revision, &self.revision)
            && let Some(index) = self.hits.iter().position(|old| *old == hit)
        {
            self.hits.remove(index);
            self.changed();
        }
    }

    fn changed(&mut self) {
        self.revision = Arc::new(());
        self.expanded &= !self.hits.is_empty();
        self.feedback =
            (self.hits.len() == LIMIT).then_some("Pin limit reached. Unpin a match to make room.");
    }

    pub(super) fn copy(&mut self, report: &TriageReport) {
        self.feedback = Some(
            if match_excerpt(report, &self.hits)
                .is_some_and(|text| w11term::clipboard::write(&text).is_ok())
            {
                "Copied pinned matches"
            } else {
                "Couldn’t copy pinned matches. Try again."
            },
        );
    }

    pub(super) fn toggle_button(
        &self,
        report: &TriageReport,
        hit: Hit,
        query: Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let pinned = self.existing(report, hit).is_some();
        let enabled = pinned || self.hits.len() < LIMIT;
        let (label, glyph) = if pinned {
            ("Unpin triage match", "\u{e77a}")
        } else {
            ("Pin triage match", "\u{e718}")
        };
        let revision = self.revision.clone();
        title_tools::button(label)
            .is_enabled(enabled)
            .on_click(
                ctx.callback(move |_| send(Event::TogglePin(query.clone(), revision.clone(), hit))),
            )
            .content(FontIcon::new().glyph(glyph))
            .tooltip_with(title_tools::below(if enabled {
                label
            } else {
                "Unpin a match to make room"
            }))
    }

    pub(super) fn list(
        &self,
        report: &TriageReport,
        review: Option<View>,
        can_inspect: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        let rows =
            self.hits.iter().enumerate().map(|(index, &hit)| {
                let revision = self.revision.clone();
                let inspect = self.revision.clone();
                let id = &report.collection.samples[hit.sample()].id;
                let title = format!("{id} · {} line {}", hit.stream(), hit.line());
                let label = format!("Remove {title}");
                KeyedView::new(
                    format!("pin-{index}"),
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(4.0)
                        .children((
                            StackPanel::new().children((
                                HyperlinkButton::new()
                                    .horizontal_alignment(HorizontalAlignment::Left)
                                    .is_enabled(can_inspect)
                                    .automation_name(format!("Inspect pinned {title}"))
                                    .on_click(ctx.callback(move |_| {
                                        send(Event::InspectPin(inspect.clone(), hit))
                                    }))
                                    .content(title),
                                TextBlock::new()
                                    .text(hit.excerpt(report))
                                    .text_wrapping(TextWrapping::Wrap)
                                    .is_text_selection_enabled(true),
                            )),
                            title_tools::button(&label)
                                .grid_column(1)
                                .on_click(ctx.callback(move |_| {
                                    send(Event::RemovePin(revision.clone(), hit))
                                }))
                                .content(FontIcon::new().glyph("\u{e77a}"))
                                .tooltip_with(title_tools::below(label)),
                        )),
                )
            });
        let expand = self.revision.clone();
        let copy = self.revision.clone();
        let heading = format!("Pinned matches · {}", self.hits.len());
        let label = "Copy pinned matches";
        KeyedView::new(
            "find-pins",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(4.0)
                .children((
                    Expander::new()
                        .automation_name("Pinned matches")
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .is_expanded(self.expanded)
                        .on_is_expanded_changed(
                            ctx.callback(move |show| send(Event::ExpandPins(expand.clone(), show))),
                        )
                        .slots([
                            SlotView::new(ExpanderSlot::Header, TextBlock::new().text(heading)),
                            SlotView::new(
                                ExpanderSlot::Content,
                                StackPanel::new().spacing(8.0).keyed_children(rows),
                            ),
                        ]),
                    StackPanel::new()
                        .grid_column(1)
                        .vertical_alignment(VerticalAlignment::Top)
                        .orientation(Orientation::Horizontal)
                        .children((
                            title_tools::button(label)
                                .on_click(
                                    ctx.callback(move |_| send(Event::CopyPins(copy.clone()))),
                                )
                                .content(FontIcon::new().glyph("\u{e8c8}"))
                                .tooltip_with(title_tools::below(label)),
                            review.unwrap_or_else(View::empty),
                        )),
                )),
        )
    }
}

/// Keep the visible snippet boundaries and original line numbers. A new
/// heading identifies each change of check or stream to the citation reader.
pub(in crate::app) fn match_excerpt(report: &TriageReport, hits: &[Hit]) -> Option<String> {
    let mut text = String::new();
    let mut last = None;
    for &hit in hits {
        let check = report.collection.samples.get(hit.sample())?;
        let stream = hit.stream();
        let snippet = hit.excerpt(report);
        if snippet.is_empty() {
            return None;
        }
        if last != Some((hit.sample(), stream)) {
            if last.is_some() {
                text.push('\n');
            }
            let _ = writeln!(
                text,
                "Linux performance sample · {} · {}",
                check.id,
                status_label(check.status)
            );
            if last.is_none() {
                let label = if hits.len() == 1 {
                    "Single matching line"
                } else {
                    "Pinned search excerpts"
                };
                let _ = writeln!(text, "{label} · An ellipsis can indicate omitted text");
            }
            text.push_str(&excerpt_heading(&check.id, stream, check.fallback_source()));
            let output = if stream == "stderr" {
                &check.stderr
            } else {
                &check.stdout
            };
            if output.at_byte_limit {
                text.push_str("[Capture byte limit reached]\n");
            }
            last = Some((hit.sample(), stream));
        }
        let _ = writeln!(text, "{}: {snippet}", hit.line());
    }
    last.map(|_| text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::triage::tests::process_report;
    use w11term::triage_search::search;

    #[test]
    fn selection_survives_queries_and_deduplicates_only_identical_excerpts_of_one_row() {
        let report = process_report(
            &format!(
                "hidden\nleft {} right\nalpha beta\nhidden",
                "雪".repeat(200)
            ),
            None,
        );
        let hit = |query| search(&report, query).unwrap().next().unwrap();
        let mut state = Search::default();
        for term in ["left", "right", "alpha", "unavailable", "240"] {
            state.edit(term.into());
            let pins = &mut state.pins;
            pins.toggle(&report, &pins.revision.clone(), hit(term));
        }
        let mut pins = state.pins;
        assert_eq!(pins.hits.len(), 5);
        let first = pins.revision.clone();
        let text = match_excerpt(&report, &pins.hits).unwrap();
        assert!(text.contains("2: left ") && text.contains(" right\n3: alpha beta"));
        assert!(text.contains("pidstat stderr excerpt\n1: pidstat unavailable"));
        assert!(text.contains("top stdout excerpt\n2: 13 240 stale"));
        assert!(!text.contains("hidden") && !text.contains(&"雪".repeat(40)));
        pins.toggle(&report, &first, hit("beta"));
        assert_eq!(pins.hits.len(), 4);
        pins.remove(&first, hit("left"));
        pins.toggle(&report, &first, hit("alpha"));
        assert_eq!(pins.hits[0], hit("left"));
        assert!(!pins.hits.contains(&hit("alpha")));
    }

    #[test]
    fn full_list_never_evicts_a_selection_or_blocks_removal() {
        let report = process_report(&"row\n".repeat(LIMIT + 1), None);
        let mut pins = Pins::default();
        assert!(match_excerpt(&report, &pins.hits).is_none());
        for hit in search(&report, "row").unwrap() {
            pins.toggle(&report, &pins.revision.clone(), hit);
        }
        assert_eq!(pins.hits.len(), LIMIT);
        assert_eq!(pins.hits[0].line(), 1);
        pins.toggle(&report, &pins.revision.clone(), pins.hits[0]);
        assert_eq!(pins.hits.len(), LIMIT - 1);
    }
}
