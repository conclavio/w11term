//! Compare the two current edits locally. The exact preview is the only
//! material that can become an attachment. Never recover a command or stream.
use super::*;
use crate::app::text_diff::{Difference, Edit as Change};
use std::fmt::Write;

pub(super) struct Preview {
    text: String,
    changed: bool,
}

impl results::Results {
    pub(super) fn pair(&self) -> Option<[(usize, &results::Entry); 2]> {
        let mut picked = self.entries.iter().enumerate().filter(|(_, e)| e.included);
        let pair = [picked.next()?, picked.next()?];
        picked.next().is_none().then_some(pair)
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
    pub(super) fn build(entries: [(usize, &results::Entry); 2]) -> Self {
        match Self::changes(entries) {
            Ok(text) => Self {
                text,
                changed: true,
            },
            Err(message) => Self {
                text: message.into(),
                changed: false,
            },
        }
    }

    fn changes(entries: [(usize, &results::Entry); 2]) -> Result<String, &'static str> {
        let [(a, before), (b, after)] = entries;
        let diff = Difference::review_output(&normalized(&before.text)?, &normalized(&after.text)?);
        if diff.changes.is_empty() {
            return Err("The two edited results are identical.");
        }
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
        Ok(text)
    }

    pub(super) fn fits(&self, limit: usize) -> bool {
        self.changed && self.text.len() <= limit
    }

    pub(super) fn into_text(self) -> String {
        self.text
    }

    pub(super) fn view(
        &self,
        page: &PageState,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
    ) -> View {
        let attach = page.scratchpad.revision.clone();
        let close = attach.clone();
        let fits = self.fits(page.input_limit.bytes());
        let hint = if !self.changed {
            "Comparison".to_owned()
        } else if !page.can_attach() {
            "Finish the existing attachment or redaction to attach changes.".to_owned()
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
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    TextBlock::new()
                        .text(hint)
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    if fits && page.can_attach() {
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
                    title_tools::button("Close scratchpad comparison")
                        .grid_column(2)
                        .is_enabled(idle)
                        .on_click(
                            ctx.callback(move |_| event(id, Edit::CloseComparison(close.clone()))),
                        )
                        .content(FontIcon::new().glyph("\u{e8bb}"))
                        .tooltip_with(title_tools::below("Close scratchpad comparison")),
                )),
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
        let same = Preview::build(items.pair().unwrap());
        assert!(!same.fits(usize::MAX));
        items.edit(&second, "b\u{1b}\rsame".into());
        let preview = Preview::build(items.pair().unwrap());
        assert!(preview.fits(16 * 1024));
        assert!(preview.text.contains(progress::PARTIAL));
        assert!(preview.text.contains("Result 2 · Capture truncated"));
        assert!(!preview.text.contains('\u{1b}'));
        assert!(!preview.text.contains("same"));
        items.edit(&second, "x\n".repeat(200_001));
        assert!(!Preview::build(items.pair().unwrap()).fits(usize::MAX));
        assert!(normalized(&"x\r\n".repeat(200_000)).is_ok());
    }
}
