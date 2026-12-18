//! Inspect a retained entry without changing the log cursor or its history.
use super::*;
use anyhow::{Context, ensure};
use std::ops::Range;
use w11term::clipboard;

#[derive(Clone, Copy)]
pub(super) enum Request {
    Copy(u32),
    Inspect,
}

pub(super) enum Action {
    Copy,
    Page(usize),
}

impl Source {
    pub(super) fn entry(&self, line: usize, cancel: &TransferCancel) -> anyhow::Result<String> {
        ensure!(!cancel.is_cancelled(), "Reading cancelled");
        let disk;
        let text = match &self.snapshot.lines {
            Lines::InMemory(lines) => lines
                .get(line)
                .context("The log entry is unavailable")?
                .as_ref(),
            Lines::Indexed(index) => {
                disk = index.full_line(line, cancel)?;
                &disk
            }
        };
        let text = self.timestamps.for_line(text);
        ensure!(
            text.len() <= clipboard::MAX_TEXT,
            "The log entry exceeds 1 MiB"
        );
        Ok(text.into_owned())
    }
}

impl Reader {
    pub(super) fn active_line(&self) -> Option<usize> {
        let line = self
            .page
            .context
            .map(|context| context.line)
            .or(self.focus)?;
        self.page
            .rows
            .iter()
            .any(|row| row.line == line)
            .then_some(line)
    }

    pub(super) fn request_entry(&mut self, request: Request, ctx: &ComponentContext<Self>) {
        let Some(line) = self.active_line() else {
            return;
        };
        let filter = matches!(request, Request::Inspect)
            .then(|| self.page.filter.clone())
            .flatten();
        let source = self.source.clone();
        let ticket = self.prepare();
        let Some(job) = &self.pending else { return };
        let cancel = job.cancel.clone();
        let rejected = Edit::EntryReady(
            ticket.clone(),
            line,
            request,
            Err("Reader unavailable. Try again.".into()),
        );
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = source
                    .entry(line, &cancel)
                    .map(|text| {
                        let hit = filter.and_then(|f| f.match_range(&text));
                        Entry::new(source.snapshot.first + line, text, hit)
                    })
                    .map_err(|error| format!("{error:#}"));
                Edit::EntryReady(ticket, line, request, result)
            },
            rejected,
        );
    }

    pub(super) fn finish_entry(
        &mut self,
        line: usize,
        request: Request,
        result: Result<Entry, String>,
    ) {
        self.pending = None;
        if self.active_line() != Some(line) {
            return;
        }
        match request {
            Request::Copy(sequence) => {
                self.finish_copy(line, sequence, result.map(|entry| entry.text))
            }
            Request::Inspect => match result {
                Ok(entry) => self.detail = Some(entry),
                Err(error) => self.notice = Some(format!("Could not open this entry. {error}")),
            },
        }
    }

    // No queued edit or keyboard shortcut should move the log under this view.
    pub(super) fn update_detail(&mut self, edit: Edit) {
        let Some(entry) = &mut self.detail else {
            return;
        };
        match edit {
            Edit::Restore(Travel::Back) | Edit::Shortcut(keys::Action::Escape) => {
                self.detail = None;
            }
            Edit::Detail(Action::Copy) => {
                entry.notice = Some(match clipboard::write(&entry.text) {
                    Ok(()) => format!("Copied full entry at line {}", entry.line + 1),
                    Err(error) => format!("Could not copy this entry. {error:#}"),
                });
            }
            Edit::Detail(Action::Page(page)) if page < entry.parts.len() => {
                entry.current = page;
                entry.notice = None;
            }
            _ => (),
        }
    }
}

// Cap the amount of text WinUI needs to lay out in a single paragraph.
const PART: usize = 8192;

pub(super) struct Entry {
    line: usize,
    text: String,
    parts: Vec<Range<usize>>,
    current: usize,
    hit: Option<Range<usize>>,
    notice: Option<String>,
}

impl Entry {
    fn new(line: usize, text: String, hit: Option<Range<usize>>) -> Self {
        let mut start = 0;
        let mut parts = Vec::new();
        loop {
            let end = text.floor_char_boundary((start + PART).min(text.len()));
            parts.push(start..end);
            if end == text.len() {
                break;
            }
            start = end;
        }
        let current = hit
            .as_ref()
            .and_then(|range| parts.iter().position(|p| p.contains(&range.start)))
            .unwrap_or(0);
        Self {
            line,
            text,
            parts,
            current,
            hit,
            notice: None,
        }
    }

    fn visible(&self) -> (&str, Option<Range<usize>>) {
        let part = &self.parts[self.current];
        let hit = self.hit.as_ref().and_then(|hit| {
            let from = hit.start.max(part.start);
            let to = hit.end.min(part.end);
            (from < to).then(|| from - part.start..to - part.start)
        });
        (&self.text[part.clone()], hit)
    }

    pub(super) fn view(&self, keys: &keys::Bindings, ctx: &ViewContext<Reader>) -> View {
        let (text, highlight) = self.visible();
        let body = log_text::numbered_matches_view(
            "Full log entry",
            "ssh-inventory-log",
            [(self.line, text, highlight)],
            None,
        )
        .font_size(14.0)
        .text_wrapping(TextWrapping::Wrap);
        let header =
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                .column_spacing(12.0)
                .children((
                    Button::new()
                        .automation_name("Back to log")
                        .on_click(ctx.callback(|_| Edit::Restore(Travel::Back)))
                        .content(TextBlock::new().text("← Back to log").tooltip_with(
                            title_tools::below("Return to the highlighted entry (Esc)"),
                        )),
                    TextBlock::new()
                        .grid_column(1)
                        .vertical_alignment(VerticalAlignment::Center)
                        .text(format!("Line {}", self.line + 1))
                        .font_size(18.0)
                        .font_weight(FontWeight::SEMI_BOLD),
                    Button::new()
                        .grid_column(2)
                        .on_click(ctx.callback(|_| Edit::Detail(Action::Copy)))
                        .content("Copy full entry"),
                ));
        let part = self.current;
        let total = self.parts.len();
        let footer = Grid::new()
            .grid_row(2)
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                caption(self.notice.as_deref().unwrap_or("")).text_wrapping(TextWrapping::Wrap),
                if total > 1 {
                    StackPanel::new()
                        .grid_column(1)
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .is_enabled(part > 0)
                                .on_click(ctx.callback(move |_| {
                                    Edit::Detail(Action::Page(part.saturating_sub(1)))
                                }))
                                .content("Previous part"),
                            TextBlock::new()
                                .text(format!("Part {} of {total}", part + 1))
                                .vertical_alignment(VerticalAlignment::Center),
                            Button::new()
                                .is_enabled(part + 1 < total)
                                .on_click(
                                    ctx.callback(move |_| Edit::Detail(Action::Page(part + 1))),
                                )
                                .content("Next part"),
                        ))
                } else {
                    View::empty()
                },
            ));
        Border::new()
            .background(Color::rgb(29, 31, 35))
            .padding(14.0)
            .content(
                Grid::new()
                    .key_accelerators(keys.accelerators(ctx))
                    .rows([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                    .row_spacing(10.0)
                    .children((
                        header,
                        Border::new()
                            .grid_row(1)
                            .background(Color::rgb(14, 16, 20))
                            .border_brush(Color::rgb(55, 60, 68))
                            .border_thickness(1.0)
                            .corner_radius(7.0)
                            .padding(10.0)
                            .content(Grid::new().keyed_children([KeyedView::new(
                                format!("entry-{part}"),
                                ScrollViewer::new().content(body),
                            )])),
                        footer,
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detail_preserves_utf8_and_highlights_across_parts() {
        let text = format!("{}😀{}界end", "a".repeat(PART - 1), "b".repeat(PART - 6));
        let mut entry = Entry::new(9, text.clone(), Some(PART - 1..text.len()));
        assert_eq!(entry.current, 1);
        let mut joined = String::new();
        let mut highlighted = String::new();
        for i in 0..entry.parts.len() {
            entry.current = i;
            let (part, highlight) = entry.visible();
            assert!(part.len() <= PART);
            joined.push_str(part);
            if let Some(range) = highlight {
                highlighted.push_str(&part[range]);
            }
        }
        assert_eq!(joined, text);
        assert_eq!(highlighted, text[PART - 1..]);
        assert_eq!(Entry::new(0, String::new(), None).visible(), ("", None));
    }

    #[test]
    fn detail_ignores_stale_replies_and_dismisses_without_moving_the_log() {
        let mut doc = Document::new(Snapshot::new("before\ncurrent"));
        doc.selected_line = Some(1);
        let mut reader = Reader::new(doc.popout_source("Log".into()).unwrap());
        let open = || Ok(Entry::new(1, "current".into(), None));
        reader.finish_entry(0, Request::Inspect, open());
        assert!(reader.detail.is_none());
        reader.finish_entry(1, Request::Inspect, Err("over limit".into()));
        assert!(reader.notice.as_deref().unwrap().contains("over limit"));
        for leave in [
            Edit::Restore(Travel::Back),
            Edit::Shortcut(keys::Action::Escape),
        ] {
            reader.finish_entry(1, Request::Inspect, open());
            reader.update_detail(Edit::Detail(Action::Page(7)));
            reader.update_detail(Edit::Shortcut(keys::Action::Next));
            reader.update_detail(Edit::Restore(Travel::Forward));
            assert_eq!(reader.detail.as_ref().unwrap().visible().0, "current");
            reader.update_detail(leave);
            assert!(reader.detail.is_none());
            assert_eq!(reader.active_line(), Some(1));
            assert!(!reader.history.can_back());
        }
    }
}
