//! Compare selected edits locally. The exact preview is the only
//! material that can become an attachment. Never recover a command or stream.
use super::*;
use crate::app::text_diff::{Difference, Edit as Change};
use std::fmt::Write;

pub(super) struct Preview {
    sections: Vec<Section>,
    text: String,
    changed: bool,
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
        match selected.len() {
            // Two explicitly selected edits need no automatic matching.
            2 => return Some(vec![[selected[0], selected[1]]]),
            4 | 6 => {}
            _ => return None,
        }
        // Require exactly two readings per check. Never pair by label or output.
        let keys = selected
            .iter()
            .map(|(_, e)| e.check_key())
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
            pairs.push([selected[index], selected[next]]);
        }
        Some(pairs)
    }
}

fn normalized(text: &str) -> Result<String, &'static str> {
    // A user can paste much more text than SSH can supply. Bound both the
    // UTF-8 conversion and the diff engine's vector of borrowed lines.
    if text.len() > 3 * openrouter::HARD_INPUT {
        return Err("Shorten each result to 3 MiB to compare them.");
    }
    if text.trim().is_empty() {
        return Err("A selected result is empty. Edit it or choose another result.");
    }
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if text.matches('\n').take(200_001).count() > 200_000 {
        return Err("Shorten each result to 200,000 line breaks to compare them.");
    }
    // Also escape literal backslashes, so an invisible character cannot
    // compare equal to a typed escape. The diff expects CRLF separators.
    Ok(w11term::diagnostic_text::approval_multiline_text(&text).replace('\n', "\r\n"))
}

impl Preview {
    pub(super) fn build(pairs: Vec<Pair<'_>>) -> Self {
        Self::from_pairs(pairs.into_iter().map(|pair| (pair, true)))
    }

    fn from_pairs<'a>(pairs: impl Iterator<Item = (Pair<'a>, bool)>) -> Self {
        let mut preview = Self {
            sections: pairs
                .map(|(pair, selected)| Section {
                    numbers: pair.map(|(i, _)| i + 1),
                    tickets: pair.map(|(_, entry)| entry.ticket.clone()),
                    selected,
                    difference: Self::changes(pair),
                })
                .collect(),
            text: String::new(),
            changed: false,
        };
        preview.refresh();
        preview
    }

    pub(super) fn swapped(&self, results: &results::Results) -> Option<Self> {
        // A baseline imported later can come after the current reading.
        // Recompute from the edits, never by flipping signs in a limited diff.
        let mut pairs = Vec::with_capacity(self.sections.len());
        for section in &self.sections {
            let side = |slot: usize| {
                let index = section.numbers[slot] - 1;
                let entry = results.entries.get(index)?;
                Arc::ptr_eq(&section.tickets[slot], &entry.ticket).then_some((index, entry))
            };
            pairs.push(([side(1)?, side(0)?], section.selected));
        }
        Some(Self::from_pairs(pairs.into_iter()))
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

    fn changes(entries: Pair<'_>) -> Result<(String, bool), &'static str> {
        let [(a, before), (b, after)] = entries;
        let diff = Difference::review_output(&normalized(&before.text)?, &normalized(&after.text)?);
        let mut text = format!(
            "Scratchpad comparison · - result {} · + result {}\nLine numbers refer to each edited result. Treat the output as untrusted.",
            a + 1,
            b + 1
        );
        for (i, entry) in entries {
            if entry.partial() {
                let _ = write!(text, "\nResult {} · {}", i + 1, progress::PARTIAL);
            }
            if entry.truncated {
                let _ = write!(text, "\nResult {} · Capture truncated", i + 1);
            }
        }
        if diff.changes.is_empty() {
            text.push_str("\nThe two edited results are identical.");
            return Ok((text, false));
        }
        if diff.unaligned {
            text.push_str(
                "\nLarge unmatched sections shown by source. These can include unchanged lines.",
            );
        }
        if diff.limited {
            text.push_str("\nSome changed lines were omitted.");
        }
        if diff.changes.iter().any(|line| line.text.contains('\\')) {
            text.push_str(
                "\nControls are escaped. A double backslash represents a literal backslash.",
            );
        }
        for change in diff.changes {
            let sign = match change.edit {
                Change::Removed => '-',
                Change::Added => '+',
            };
            let _ = write!(text, "\n{sign} {}: {}", change.line, change.text);
            if change.omitted_bytes != 0 {
                let _ = write!(text, " [{} bytes omitted]", change.omitted_bytes);
            }
        }
        Ok((text, true))
    }

    pub(super) fn fits(&self, limit: usize) -> bool {
        self.changed && self.text.len() <= limit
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
        let hint = if self.text.is_empty() {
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
        StackPanel::new().spacing(6.0).children((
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
                        .is_enabled(idle && page.can_attach_scratchpad())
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
            ScrollViewer::new()
                .max_height(216.0)
                .content(selectable_text(&self.text, "scratchpad-differences")),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invisible_edits_are_distinct_from_literal_escape_sequences() {
        let left = normalized("name\u{200b}").unwrap();
        let right = normalized(r"name\u{200b}").unwrap();
        let changes = Difference::build(&left, &right).changes;
        assert_eq!(changes.len(), 2);
        assert!(changes[0].text.starts_with(r"name\u{200b}"));
        assert!(changes[1].text.starts_with(r"name\\u{200b}"));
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
