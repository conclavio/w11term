use super::*;
use std::io::Write;

#[derive(Clone, PartialEq)]
pub struct Offer {
    pub(super) query: String,
    pub(super) range: Range<usize>,
}

#[derive(Clone, Copy)]
pub enum Destination {
    Copy,
    Save,
}

pub struct Lines {
    count: usize,
    text: String,
}

pub(super) fn menu(
    pane: u64,
    link: CommandLink,
    offer: Option<Box<Offer>>,
    sender: LocalSender<Message>,
) -> View {
    const COPY: &str = "Copy all matching output lines";
    const SAVE: &str = "Save matching output lines…";
    const SHOW: &str = "Show matching output lines";
    title_tools::button("Matching output options")
        .width(20.0)
        .height(32.0)
        .is_enabled(offer.is_some())
        .content(TextBlock::new().text("▾").tooltip_with(title_tools::below(
            "Browse, copy or save matching lines from this command",
        )))
        .menu(Menu::new(
            [
                MenuItem::item("browse", SHOW),
                MenuItem::item("copy", COPY),
                MenuItem::item("save", SAVE),
            ],
            sender.callback(move |label: String| {
                let Some(offer) = offer.clone() else {
                    return Message::ControlIdle;
                };
                let request = match label.as_str() {
                    SHOW => navigation::Request::Browse(offer, None),
                    COPY => navigation::Request::Lines(offer, Destination::Copy),
                    SAVE => navigation::Request::Lines(offer, Destination::Save),
                    _ => return Message::ControlIdle,
                };
                Message::History(Action::InPane(pane, HistoryAction::Preview(link, request)))
            }),
        ))
}

// Return the byte offset and contents of each logical line. A CRLF is one
// break. Blank lines still count toward the source line numbers.
pub(super) fn records(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut offset = 0;
    text.split_inclusive(['\r', '\n']).filter_map(move |part| {
        let start = offset;
        offset += part.len();
        if part == "\n" && start > 0 && text.as_bytes()[start - 1] == b'\r' {
            return None;
        }
        Some((start, part.trim_end_matches(['\r', '\n'])))
    })
}

// Each source line contributes at most once. Keep repeated identical records,
// tabs and indentation, even when they extend past the history preview.
pub(super) fn collect(output: &str, query: &str, cancelled: impl Fn() -> bool) -> Option<Lines> {
    if query.is_empty() || query.contains(['\r', '\n']) {
        return None;
    }
    let pattern = output_matcher(query)?;
    let mut text = String::new();
    let mut count = 0;
    for (index, (_, line)) in records(output).enumerate() {
        if index.is_multiple_of(1024) && cancelled() {
            return None;
        }
        if !pattern.is_match(line) {
            continue;
        }
        if count > 0 {
            text.push_str("\r\n");
        }
        text.push_str(line);
        count += 1;
    }
    (count != 0).then_some(Lines { count, text })
}

impl TerminalApp {
    pub(super) fn deliver_history_lines(
        &mut self,
        id: TabId,
        pane: u64,
        link: CommandLink,
        destination: Destination,
        lines: Option<Lines>,
        ctx: &ComponentContext<Self>,
    ) {
        let Page::CommandHistory(page) = &mut self.tabs.get_mut(id).unwrap().page else {
            return;
        };
        let Some(Lines { count, text }) = lines else {
            page.feedback = "Matching lines unavailable. Try again.".into();
            return;
        };
        match destination {
            Destination::Copy => {
                page.feedback = match w11term::clipboard::write(&text) {
                    Ok(()) if count == 1 => "Copied one matching line".into(),
                    Ok(()) => format!("Copied {count} matching lines"),
                    Err(error) => format!("Could not copy to clipboard · {error}"),
                };
            }
            Destination::Save if self.export.pending.is_some() => {
                page.feedback = "Another export is in progress".into();
            }
            Destination::Save => {
                page.feedback.clear();
                self.begin_text_export(
                    text_export::Subject::CommandMatches(pane, link.id),
                    move |file| file.write_all(text.as_bytes()),
                    ctx,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_complete_lines_once_per_record_using_literal_unicode_search() {
        let first = format!("\tÄ. ä. {}  ", "雪".repeat(10_000));
        let output = format!("header\r{first}\r\näx\nä.\n\nä.\rignored");
        let lines = collect(&output, "ä.", || false).unwrap();
        assert_eq!(lines.count, 3);
        assert_eq!(lines.text, format!("{first}\r\nä.\r\nä."));
    }

    #[test]
    fn never_offers_partial_text_or_a_clipboard_clear() {
        for term in ["", "\r", "missing", "x\ny"] {
            assert!(collect("x\ny", term, || false).is_none());
        }
        let calls = std::cell::Cell::new(0);
        let cancelled = || {
            calls.set(calls.get() + 1);
            calls.get() > 1
        };
        assert!(collect(&"x\n".repeat(2048), "x", cancelled).is_none());
        assert_eq!(calls.get(), 2);
    }
}
