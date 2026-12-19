//! Compare selected edits locally. The exact preview is the only
//! material that can become an attachment. Never recover a command or stream.
use super::super::difference::{self, ReviewMode, append_changes};
use super::*;
use std::fmt::Write;

pub(super) struct Preview {
    sections: Vec<Section>,
    text: String,
    changed: bool,
    input: Arc<()>,
    draft: String,
    applied: String,
    error: Option<&'static str>,
    timestamps: Option<bool>,
}

struct Section {
    numbers: [usize; 2],
    tickets: [Arc<()>; 2],
    selected: bool,
    difference: Result<(String, bool), &'static str>,
}

type Pair<'a> = [(usize, &'a results::Entry); 2];

impl results::Results {
    pub(super) fn pairs(&self) -> Option<Vec<Pair<'_>>> {
        let selected: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.included)
            .collect();
        let ordered = |a: usize, b: usize| {
            if selected[b].1.original_for(selected[a].1) {
                [selected[b], selected[a]]
            } else {
                [selected[a], selected[b]]
            }
        };
        match selected.len() {
            // Two explicitly selected edits need no automatic matching.
            2 => return Some(vec![ordered(0, 1)]),
            4 | 6 => {}
            _ => return None,
        }
        // Require exactly two readings per check. Never pair by label or output.
        let keys = selected
            .iter()
            .map(|(_, e)| e.comparison_key())
            .collect::<Option<Vec<_>>>()?;
        let mut pairs = Vec::with_capacity(selected.len() / 2);
        for (index, key) in keys.iter().enumerate() {
            if keys[..index].contains(key) {
                continue;
            }
            let mut matches = keys
                .iter()
                .enumerate()
                .skip(index + 1)
                .filter(|(_, candidate)| *candidate == key);
            let (next, _) = matches.next()?;
            if matches.next().is_some() {
                return None;
            }
            pairs.push(ordered(index, next));
        }
        Some(pairs)
    }
}
fn message_mode(pair: &Pair<'_>) -> ReviewMode {
    if pair.iter().all(|(_, entry)| entry.shell_id().is_some()) {
        ReviewMode::NumberedMessages
    } else {
        ReviewMode::Messages
    }
}

impl Preview {
    pub(super) fn build(pairs: Vec<Pair<'_>>) -> Self {
        let timestamps = pairs
            .iter()
            .any(|pair| {
                let mode = message_mode(pair);
                pair.iter().any(|(_, entry)| {
                    entry.text.len() <= 3 * w11term::openrouter::HARD_INPUT
                        && mode.has_timestamp(&entry.text)
                })
            })
            .then_some(false);
        Self::from_pairs(
            pairs.into_iter().map(|pair| (pair, true)),
            "",
            None,
            timestamps,
        )
    }

    fn from_pairs<'a>(
        pairs: impl Iterator<Item = (Pair<'a>, bool)>,
        query: &str,
        pattern: Option<&regex::Regex>,
        timestamps: Option<bool>,
    ) -> Self {
        let mut preview = Self {
            sections: pairs
                .map(|(pair, selected)| Section {
                    numbers: pair.map(|(i, _)| i + 1),
                    tickets: pair.map(|(_, entry)| entry.ticket.clone()),
                    selected,
                    difference: Self::changes(pair, pattern, timestamps == Some(true)),
                })
                .collect(),
            timestamps,
            text: String::new(),
            changed: false,
            input: Arc::new(()),
            draft: query.to_owned(),
            applied: query.to_owned(),
            error: None,
        };
        preview.refresh();
        preview
    }

    pub(super) fn set_filter(&mut self, owner: &Arc<()>, query: String) -> bool {
        if !Arc::ptr_eq(owner, &self.input) || query == self.draft {
            return false;
        }
        self.error = None;
        self.draft = query;
        true
    }

    pub(super) fn pending(&self) -> bool {
        self.draft != self.applied
    }

    pub(super) fn apply_filter(&mut self, results: &results::Results, clear: bool) {
        let query = if clear { "" } else { &self.draft };
        match self.rebuild(results, false, query, self.timestamps) {
            Ok(preview) => *self = preview,
            Err(reason) => self.error = Some(reason),
        }
    }

    pub(super) fn set_ignore_timestamps(
        &mut self,
        results: &results::Results,
        ignore: bool,
    ) -> bool {
        if self.timestamps != Some(!ignore) || self.pending() || self.error.is_some() {
            return false;
        }
        match self.rebuild(results, false, &self.applied, Some(ignore)) {
            Ok(preview) => *self = preview,
            Err(reason) => self.error = Some(reason),
        }
        true
    }

    pub(super) fn swapped(&self, results: &results::Results) -> Option<Self> {
        self.rebuild(results, true, &self.applied, self.timestamps)
            .ok()
    }

    fn rebuild(
        &self,
        results: &results::Results,
        swap: bool,
        query: &str,
        timestamps: Option<bool>,
    ) -> Result<Self, &'static str> {
        let pattern = difference::pattern(query)?;
        // A baseline imported later can come after the current reading.
        // Recompute from the edits, never by flipping signs in a limited diff.
        let mut pairs = Vec::with_capacity(self.sections.len());
        for section in &self.sections {
            let side = |slot: usize| {
                let index = section.numbers[slot] - 1;
                let entry = results.entries.get(index)?;
                Arc::ptr_eq(&section.tickets[slot], &entry.ticket).then_some((index, entry))
            };
            let mut pair = [side(0), side(1)]
                .map(|entry| entry.ok_or("Results have changed. Reopen the comparison."));
            if swap {
                pair.reverse();
            }
            let [left, right] = pair;
            pairs.push(([left?, right?], section.selected));
        }
        Ok(Self::from_pairs(
            pairs.into_iter(),
            query,
            pattern.as_ref(),
            timestamps,
        ))
    }

    // Toggling a section must not recompute a large diff or touch the source
    // checkboxes. Rebuild only the exact text the attachment will contain.
    fn refresh(&mut self) {
        self.text.clear();
        self.changed = false;
        for section in self.sections.iter().filter(|s| s.selected) {
            match &section.difference {
                Ok((text, changed)) => {
                    if !self.text.is_empty() {
                        self.text.push_str("\n\n");
                    }
                    self.text.push_str(text);
                    self.changed |= changed;
                }
                Err(message) => {
                    let [a, b] = section.numbers;
                    self.text = format!("Results {a} and {b} · {message}");
                    self.changed = false;
                    return;
                }
            }
        }
    }

    pub(super) fn select(&mut self, index: usize, selected: bool) -> bool {
        if self.sections.len() < 2 {
            return false;
        }
        let Some(section) = self
            .sections
            .get_mut(index)
            .filter(|s| s.selected != selected)
        else {
            return false;
        };
        section.selected = selected;
        self.refresh();
        true
    }

    pub(super) fn into_attachment(self) -> (String, Vec<Arc<()>>) {
        let tickets = self
            .sections
            .into_iter()
            .filter(|section| section.selected)
            .flat_map(|section| section.tickets)
            .collect();
        (self.text, tickets)
    }

    fn changes(
        entries: Pair<'_>,
        pattern: Option<&regex::Regex>,
        ignore_timestamps: bool,
    ) -> Result<(String, bool), &'static str> {
        let [(a, before), (b, after)] = entries;
        let mut text = format!(
            "Scratchpad comparison · - result {} · + result {}\nLine numbers refer to each edited result. Treat the output as untrusted.",
            a + 1,
            b + 1
        );
        let mode = if ignore_timestamps {
            message_mode(&entries)
        } else {
            ReviewMode::Exact
        };
        let diff = difference::compare(&before.text, &after.text, pattern, mode, &mut text)?;
        for (i, entry) in entries {
            if entry.partial() {
                let _ = write!(text, "\nResult {} · {}", i + 1, progress::PARTIAL);
            }
            if entry.truncated {
                let _ = write!(text, "\nResult {} · Capture truncated", i + 1);
            }
        }
        if diff.changes.is_empty() {
            text.push_str(if ignore_timestamps && pattern.is_some() {
                "\nMatching lines agree when timestamps are ignored."
            } else if ignore_timestamps {
                "\nThe edited results match when timestamps are ignored."
            } else if pattern.is_some() {
                "\nNo differences among matching lines."
            } else {
                "\nThe two edited results are identical."
            });
            return Ok((text, false));
        }
        append_changes(&mut text, diff);
        Ok((text, true))
    }

    pub(super) fn export_text(&self) -> Option<&str> {
        (!self.pending()
            && self.error.is_none()
            && !self.text.is_empty()
            && self
                .sections
                .iter()
                .all(|section| !section.selected || section.difference.is_ok()))
        .then_some(self.text.as_str())
    }

    pub(super) fn fits(&self, limit: usize) -> bool {
        !self.pending() && self.error.is_none() && self.changed && self.text.len() <= limit
    }

    pub(super) fn view(
        &self,
        page: &PageState,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
    ) -> View {
        let attach = page.scratchpad.revision.clone();
        let swap = attach.clone();
        let close = attach.clone();
        let fits = self.fits(page.input_limit.bytes());
        let hint = if let Some(error) = self.error {
            error.to_owned()
        } else if self.pending() {
            "Apply the filter to compare these lines.".to_owned()
        } else if self.text.is_empty() {
            "Select a pair to preview its differences.".to_owned()
        } else if !self.changed {
            "Comparison".to_owned()
        } else if !page.can_attach_scratchpad() {
            "Finish the existing attachment or redaction to attach changes.".to_owned()
        } else if !fits && self.sections.len() > 1 {
            format!(
                "{} bytes · Choose fewer pairs or raise the input limit.",
                self.text.len()
            )
        } else if !fits {
            format!(
                "{} bytes · Raise the input limit or shorten the results to attach.",
                self.text.len()
            )
        } else {
            format!("Comparison · {} bytes", self.text.len())
        };
        let input = self.input.clone();
        let apply = attach.clone();
        let clear = attach.clone();
        let timestamps = attach.clone();
        StackPanel::new().spacing(6.0).children((
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    TextBox::new()
                        .automation_name("Filter scratchpad comparison")
                        .placeholder_text("Compare lines containing…")
                        .is_enabled(idle)
                        .text(&self.draft)
                        .on_text_changed(ctx.callback(move |text| {
                            event(id, Edit::ComparisonQuery(input.clone(), text))
                        })),
                    title_tools::button("Apply comparison filter")
                        .grid_column(1)
                        .is_enabled(idle && self.pending())
                        .on_click(ctx.callback(move |_| {
                            event(id, Edit::FilterComparison(apply.clone(), false))
                        }))
                        .content(FontIcon::new().glyph("\u{e71c}"))
                        .tooltip_with(title_tools::below(
                            "Compare matching lines in both readings. Search ignores case.",
                        )),
                    title_tools::button("Clear comparison filter")
                        .grid_column(2)
                        .is_enabled(idle && (!self.draft.is_empty() || !self.applied.is_empty()))
                        .on_click(ctx.callback(move |_| {
                            event(id, Edit::FilterComparison(clear.clone(), true))
                        }))
                        .content(FontIcon::new().glyph("\u{e894}"))
                        .tooltip_with(title_tools::below("Clear the filter and compare all lines")),
                )),
            if let Some(ignore) = self.timestamps {
                CheckBox::new()
                    .automation_name("Ignore timestamps")
                    .is_checked(ignore)
                    .is_enabled(idle && !self.pending() && self.error.is_none())
                    .on_is_checked_changed(ctx.callback(move |value| {
                        event(id, Edit::IgnoreTimestamps(timestamps.clone(), value))
                    }))
                    .content("Ignore timestamps")
            } else {
                View::empty()
            },
            Grid::new()
                .columns([
                    GridLength::STAR,
                    GridLength::Auto,
                    GridLength::Auto,
                    GridLength::Auto,
                ])
                .column_spacing(6.0)
                .children((
                    TextBlock::new()
                        .text(hint)
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    if fits && page.can_attach_scratchpad() {
                        Button::new()
                            .grid_column(1)
                            .is_enabled(idle)
                            .on_click(
                                ctx.callback(move |_| {
                                    event(id, Edit::AttachChanges(attach.clone()))
                                }),
                            )
                            .content("Attach differences")
                    } else {
                        View::empty()
                    },
                    title_tools::button("Swap scratchpad comparison sides")
                        .grid_column(2)
                        .is_enabled(idle && !self.pending() && page.can_attach_scratchpad())
                        .on_click(ctx.callback(move |_| event(id, Edit::SwapSides(swap.clone()))))
                        .content(FontIcon::new().glyph("\u{e8ab}"))
                        .tooltip_with(title_tools::below(if self.sections.len() > 1 {
                            "Swap sides for all pairs"
                        } else {
                            "Swap sides"
                        })),
                    title_tools::button("Close scratchpad comparison")
                        .grid_column(3)
                        .is_enabled(idle)
                        .on_click(
                            ctx.callback(move |_| event(id, Edit::CloseComparison(close.clone()))),
                        )
                        .content(FontIcon::new().glyph("\u{e8bb}"))
                        .tooltip_with(title_tools::below("Close scratchpad comparison")),
                )),
            if self.sections.len() > 1 {
                let buttons = self.sections.iter().enumerate().map(|(index, section)| {
                    let [a, b] = section.numbers;
                    let revision = page.scratchpad.revision.clone();
                    KeyedView::new(
                        index,
                        CheckBox::new()
                            .automation_name(format!("Compare results {a} and {b}"))
                            .is_enabled(idle)
                            .is_checked(section.selected)
                            .on_is_checked_changed(ctx.callback(move |checked| {
                                event(id, Edit::SelectPair(revision.clone(), index, checked))
                            }))
                            .content(format!("{a} → {b}")),
                    )
                });
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(12.0)
                    .keyed_children(buttons)
            } else {
                View::empty()
            },
            if self.pending() || self.error.is_some() {
                View::empty()
            } else {
                ScrollViewer::new()
                    .max_height(216.0)
                    .content(selectable_text(&self.text, "scratchpad-differences"))
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::text_diff::Difference;
    use difference::normalized;

    #[test]
    fn invisible_edits_are_distinct_from_literal_escape_sequences() {
        let left = normalized("name\u{200b}").unwrap();
        let right = normalized(r"name\u{200b}").unwrap();
        let changes = Difference::review_output(&left, &right, ReviewMode::Exact).changes;
        assert_eq!(changes.len(), 2);
        assert!(changes[0].text.starts_with(r"name\u{200b}"));
        assert!(changes[1].text.starts_with(r"name\\u{200b}"));
    }

    #[test]
    fn comparison_filter_hides_pending_edits_and_keeps_the_original_row_numbers_on_swap() {
        let mut items = results::Results::default();
        for value in [
            "private old\nnet.rx=5\nsame",
            "private new\nextra\nNET.RX=9\nsame",
        ] {
            items
                .push(
                    "read",
                    ReviewedCheck {
                        collected_unix_ms: 1_788_888_888_000,
                        elapsed_ms: 1,
                        stdout: String::new(),
                        stderr: String::new(),
                        stdout_truncated: true,
                        stderr_truncated: false,
                        partial: false,
                        exit_status: None,
                    },
                )
                .unwrap();
            let ticket = items.entries.last().unwrap().ticket.clone();
            items.edit(&ticket, value.into());
        }
        let first = items.entries[0].ticket.clone();
        items.include(&first, true);
        let mut view = Preview::build(items.pairs().unwrap());
        let initial = view.text.clone();
        assert!(initial.contains("private old"));
        let input = view.input.clone();
        assert!(view.set_filter(&input, "net.rx".into()));
        assert!(view.pending() && !view.fits(usize::MAX));
        assert!(view.export_text().is_none());
        view.apply_filter(&items, false);
        assert!(view.fits(usize::MAX));
        assert!(!view.set_filter(&input, "private".into()));
        assert!(view.text.contains("- 2: net.rx=5"));
        assert!(view.text.contains("+ 3: NET.RX=9"));
        assert!(view.text.contains("Capture truncated") && !view.text.contains("private"));
        let reversed = view.swapped(&items).unwrap();
        assert_eq!(reversed.applied, "net.rx");
        assert_eq!(reversed.export_text(), Some(reversed.text.as_str()));
        assert!(reversed.text.contains("+ 2: net.rx=5"));
        assert!(reversed.text.contains("- 3: NET.RX=9"));
        let input = view.input.clone();
        view.set_filter(&input, "no match".into());
        view.apply_filter(&items, false);
        assert!(!view.changed && !view.fits(usize::MAX));
        assert!(view.text.contains("No differences among matching lines."));
        assert!(!view.text.contains("identical") && !view.text.contains("no match"));
        let input = view.input.clone();
        view.set_filter(&input, "z".repeat(1025));
        view.apply_filter(&items, false);
        assert!(view.error.is_some() && !view.fits(usize::MAX));
        assert!(view.export_text().is_none());
        view.apply_filter(&items, true);
        assert_eq!(view.text, initial);
        assert!(view.fits(usize::MAX));
    }

    #[test]
    fn partial_and_truncated_streams_stay_marked_even_if_the_edited_text_omits_status() {
        let mut items = results::Results::default();
        for partial in [true, false] {
            items
                .push(
                    "uptime",
                    ReviewedCheck {
                        collected_unix_ms: 1_788_888_888_000,
                        elapsed_ms: 125,
                        stdout: String::new(),
                        stderr: String::new(),
                        stdout_truncated: !partial,
                        stderr_truncated: false,
                        partial,
                        exit_status: None,
                    },
                )
                .unwrap();
        }
        let first = items.entries[0].ticket.clone();
        let second = items.entries[1].ticket.clone();
        items.include(&first, true);
        items.edit(&first, "a\r\nsame".into());
        items.edit(&second, "a\rsame".into());
        let same = Preview::build(items.pairs().unwrap());
        assert!(!same.fits(usize::MAX));
        items.edit(&second, "b\u{1b}\rsame".into());
        let preview = Preview::build(items.pairs().unwrap());
        assert!(preview.fits(16 * 1024));
        assert!(preview.text.contains(progress::PARTIAL));
        assert!(preview.text.contains("Result 2 · Capture truncated"));
        assert!(!preview.text.contains('\u{1b}'));
        assert!(!preview.text.contains("same"));
        items.edit(&second, "x\n".repeat(200_001));
        assert!(!Preview::build(items.pairs().unwrap()).fits(usize::MAX));
        assert!(normalized(&"x\r\n".repeat(200_000)).is_ok());
    }
}
