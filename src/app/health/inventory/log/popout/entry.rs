//! Inspect a retained entry without changing the log cursor or its history.
use super::*;
use anyhow::{Context, ensure};
use std::ops::Range;
use w11term::clipboard;

mod find;
mod ids;
mod json;
mod marker;
pub(super) use marker::Marker;

#[derive(Clone, Copy)]
pub(super) enum Request {
    Copy(u32),
    Inspect,
    Line(usize),
}

pub(super) enum Action {
    Measure,
    Copy,
    Format(bool),
    Find(String),
    Page(usize),
}

impl Source {
    pub(super) fn read_entry(
        &self,
        line: usize,
        filter: Option<&Filtered>,
        inspect: bool,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Box<Entry>> {
        let text = self.entry(line, cancel)?;
        let hit = filter.and_then(|f| f.match_range(&text));
        let mut entry = Entry::new(self.snapshot.first + line, text, hit);
        if inspect {
            entry.formatted =
                json::format(&entry.original.text).map(|text| Content::new(text, None));
        }
        Ok(Box::new(entry))
    }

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
    pub(super) fn review_entry(
        &mut self,
        token: std::sync::Weak<()>,
        target: Option<review::Target>,
        ctx: &ComponentContext<Self>,
    ) {
        let (Some(owner), Some(entry)) = (&self.owner, &self.detail) else {
            return;
        };
        if self.pending.is_some() || !token.ptr_eq(&Arc::downgrade(&entry.token)) {
            return;
        }
        let link = if let Some(target) = target {
            let Some(link) = self
                .reviews
                .iter()
                .find(|link| link.follow_up() == Some(target))
            else {
                return;
            };
            link.clone()
        } else {
            let location = self.location();
            let sender = ctx.sender();
            let recall = sender.clone();
            let refresh = sender.clone();
            review::Link::register(
                self.keys.navigation.as_ref(),
                move |token, status| {
                    sender.send(Edit::ReviewStatus(token, status));
                },
                move |view| recall.send(Edit::Recall(view, Box::new(location.clone()))),
                move || {
                    refresh.send(Edit::RefreshReview);
                },
            )
        };
        let status = link.request(
            owner,
            token,
            target,
            entry.line + 1,
            (self.source.timestamps, self.source.snapshot.shortened),
            &entry.original.text,
        );
        if target.is_none() && status.is_ok() {
            // Each analysis gets its own marker, even when two point to
            // different matches or parts of the same original entry.
            self.reviews.push_back(link);
            if self.reviews.len() > 16 {
                self.reviews.pop_front();
            }
        }
        if let Some(entry) = &mut self.detail {
            entry.status(
                status
                    .err()
                    .unwrap_or("Opening an editable analysis…")
                    .into(),
            );
        }
    }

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

    fn target_line(&self, request: Request) -> Option<usize> {
        match request {
            Request::Line(number) => {
                // A live tail may have advanced between rendering the number
                // and processing the click. Never reinterpret it as a row index.
                let line = number.checked_sub(self.source.snapshot.first)?;
                self.page
                    .rows
                    .iter()
                    .any(|row| row.line == line)
                    .then_some(line)
            }
            Request::Inspect | Request::Copy(_) => self.active_line(),
        }
    }

    pub(super) fn request_entry(&mut self, request: Request, ctx: &ComponentContext<Self>) {
        let Some(line) = self.target_line(request) else {
            return;
        };
        let filter = (!matches!(request, Request::Copy(_)))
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
                    .read_entry(
                        line,
                        filter.as_deref(),
                        !matches!(request, Request::Copy(_)),
                        &cancel,
                    )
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
        result: Result<Box<Entry>, String>,
    ) {
        self.pending = None;
        if self.target_line(request) != Some(line) {
            return;
        }
        match request {
            Request::Copy(sequence) => {
                let number = self.source.snapshot.first + line + 1;
                self.finish_copy(
                    format!("Copied full entry at line {number}"),
                    sequence,
                    result.map(|entry| entry.original.text),
                )
            }
            Request::Inspect | Request::Line(_) => match result {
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
        if self.pending.is_some()
            && matches!(
                edit,
                Edit::Detail(_) | Edit::Shortcut(_) | Edit::Restore(Travel::Back)
            )
        {
            self.pending = None;
            self.travel = None;
            entry.notice = None;
            if matches!(edit, Edit::Shortcut(keys::Action::Escape)) {
                return;
            }
        }
        match edit {
            Edit::ReviewStatus(token, status) if token.ptr_eq(&Arc::downgrade(&entry.token)) => {
                entry.notice = Some(status.into());
            }
            Edit::Detail(Action::Measure) => {
                if let Some(at) = timing::stamp(&entry.original.text) {
                    self.reference = Some(timing::Reference {
                        line: entry.line,
                        at,
                    });
                    self.detail = None;
                }
            }
            Edit::Shortcut(keys::Action::Filter) => {
                let _ = self.keys.entry_filter.request_focus();
            }
            Edit::Detail(Action::Find(query)) if query != entry.content().find.query => {
                let content = entry.content_mut();
                content.find.start(&content.text, query);
                entry.notice = None;
            }
            Edit::Shortcut(action @ (keys::Action::Next | keys::Action::Previous)) => {
                let content = entry.content_mut();
                content
                    .find
                    .step(&content.text, action == keys::Action::Previous);
                entry.notice = None;
            }
            Edit::Shortcut(keys::Action::Escape) if !entry.content().find.query.is_empty() => {
                entry.content_mut().find = find::Find::default();
                entry.notice = None;
            }
            Edit::Restore(Travel::Back) | Edit::Shortcut(keys::Action::Escape) => {
                self.detail = None;
            }
            Edit::Detail(Action::Copy) => {
                entry.notice = Some(match clipboard::write(&entry.original.text) {
                    Ok(()) => format!("Copied full entry at line {}", entry.line + 1),
                    Err(error) => format!("Could not copy this entry. {error:#}"),
                });
            }
            Edit::Detail(Action::Format(value))
                if entry.formatted.is_some() && value != entry.pretty =>
            {
                let query = entry.content().find.query.clone();
                entry.pretty = value;
                let content = entry.content_mut();
                content.find.start(&content.text, query);
                entry.notice = None;
            }
            Edit::Detail(Action::Page(page)) if page < entry.content().layout().parts.len() => {
                let content = entry.content_mut();
                content
                    .find
                    .result
                    .as_mut()
                    .unwrap_or(&mut content.original)
                    .current = page;
                entry.notice = None;
            }
            _ => (),
        }
    }
}

// Cap the amount of text WinUI needs to lay out in a single paragraph.
const PART: usize = 8192;

pub(super) struct Entry {
    token: Arc<()>,
    line: usize,
    original: Content,
    formatted: Option<Content>,
    pretty: bool,
    notice: Option<String>,
}

struct Content {
    text: String,
    original: Layout,
    find: find::Find,
}

impl Content {
    fn new(text: String, hit: Option<Range<usize>>) -> Self {
        let original = Layout::new(&text, hit, 0);
        Self {
            text,
            original,
            find: find::Find::default(),
        }
    }

    fn layout(&self) -> &Layout {
        self.find.result.as_ref().unwrap_or(&self.original)
    }

    fn visible(&self) -> (&str, Option<Range<usize>>) {
        let (part, hit) = self.layout().visible(&self.text);
        if self.find.result.is_none() && !self.find.query.is_empty() {
            (part, None)
        } else {
            (part, hit)
        }
    }
}

struct Layout {
    parts: Vec<Range<usize>>,
    current: usize,
    hit: Option<Range<usize>>,
}

impl Layout {
    fn new(text: &str, hit: Option<Range<usize>>, anchor: usize) -> Self {
        let mut start = 0;
        let mut parts = Vec::new();
        loop {
            let limit = if start < anchor { anchor } else { text.len() };
            let end = text.floor_char_boundary((start + PART).min(limit));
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
            parts,
            current,
            hit,
        }
    }

    fn visible<'a>(&self, text: &'a str) -> (&'a str, Option<Range<usize>>) {
        let part = &self.parts[self.current];
        let hit = self.hit.as_ref().and_then(|hit| {
            let from = hit.start.max(part.start);
            let to = hit.end.min(part.end);
            (from < to).then(|| from - part.start..to - part.start)
        });
        (&text[part.clone()], hit)
    }
}

impl Entry {
    pub(super) fn find_in_log(&self) -> Option<Query> {
        let find = &self.content().find;
        find.searchable().then(|| Query {
            text: find.query.clone(),
            match_case: true,
            whole_word: false,
            regex: false,
        })
    }

    pub(super) fn status(&mut self, message: String) {
        self.notice = Some(message);
    }

    fn new(line: usize, text: String, hit: Option<Range<usize>>) -> Self {
        Self {
            token: Arc::default(),
            line,
            original: Content::new(text, hit),
            formatted: None,
            pretty: false,
            notice: None,
        }
    }

    fn content(&self) -> &Content {
        if self.pretty
            && let Some(formatted) = &self.formatted
        {
            formatted
        } else {
            &self.original
        }
    }

    fn content_mut(&mut self) -> &mut Content {
        if self.pretty
            && let Some(formatted) = &mut self.formatted
        {
            formatted
        } else {
            &mut self.original
        }
    }

    pub(super) fn view(
        &self,
        keys: &keys::Bindings,
        reference: Option<timing::Reference>,
        target: Option<review::Target>,
        ctx: &ViewContext<Reader>,
    ) -> View {
        let content = self.content();
        let time = timing::stamp(&self.original.text);
        let (text, highlight) = content.visible();
        let layout = content.layout();
        let part = layout.current;
        let total = layout.parts.len();
        let offset = layout.parts[part].start;
        let ids = content.ids();
        let body = log_text::entry_view(
            self.line,
            text,
            highlight,
            offset,
            &ids,
            ctx.callback(Edit::RelatedId),
        )
        .font_size(14.0)
        .text_wrapping(TextWrapping::Wrap);
        let header =
            Grid::new()
                .columns([
                    GridLength::Auto,
                    GridLength::STAR,
                    GridLength::Auto,
                    GridLength::Auto,
                ])
                .column_spacing(12.0)
                .children((
                    Button::new()
                        .automation_name("Back to log")
                        .on_click(ctx.callback(|_| Edit::Restore(Travel::Back)))
                        .content(TextBlock::new().text("← Back to log").tooltip_with(
                            title_tools::below("Return to the highlighted entry (Esc)"),
                        )),
                    StackPanel::new()
                        .grid_column(1)
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .vertical_alignment(VerticalAlignment::Center)
                        .children((
                            StackPanel::new().children((
                                TextBlock::new()
                                    .text(format!("Line {}", self.line + 1))
                                    .font_size(18.0)
                                    .font_weight(FontWeight::SEMI_BOLD),
                                if let Some(reference) = reference {
                                    caption(&format!(
                                        "{} from line {}",
                                        reference.difference(time),
                                        reference.line + 1
                                    ))
                                    .into()
                                } else {
                                    View::empty()
                                },
                            )),
                            if time.is_some() {
                                title_tools::button("Measure from this entry")
                                    .on_click(ctx.callback(|_| Edit::Detail(Action::Measure)))
                                    .content(FontIcon::new().glyph("\u{e823}").tooltip_with(
                                        title_tools::below("Measure elapsed time from this entry"),
                                    ))
                            } else {
                                View::empty()
                            },
                        )),
                    if self.formatted.is_some() {
                        CheckBox::new()
                            .grid_column(2)
                            .min_width(0.0)
                            .is_checked(self.pretty)
                            .on_is_checked_changed(
                                ctx.callback(|value| Edit::Detail(Action::Format(value))),
                            )
                            .content("Format JSON")
                    } else {
                        View::empty()
                    },
                    Button::new()
                        .grid_column(3)
                        .on_click(ctx.callback(|_| Edit::Detail(Action::Copy)))
                        .content(if self.pretty {
                            "Copy original"
                        } else {
                            "Copy full entry"
                        }),
                ));
        let hint = if ids.is_empty() {
            ""
        } else {
            "Click an underlined ID to find it in the log"
        };
        let entry = Arc::downgrade(&self.token);
        let footer = Grid::new()
            .grid_row(3)
            .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .children((
                        title_tools::toolbar_button(
                            "Explain full log entry…",
                            "\u{e8f2}",
                            true,
                            ctx.callback({
                                let entry = entry.clone();
                                move |_| Edit::Review(entry.clone(), None)
                            }),
                        ),
                        target.map_or_else(View::empty, |target| {
                            title_tools::toolbar_button(
                                "Attach full log entry to follow-up",
                                "\u{e723}",
                                true,
                                ctx.callback(move |_| Edit::Review(entry.clone(), Some(target))),
                            )
                        }),
                    )),
                caption(self.notice.as_deref().unwrap_or(hint))
                    .grid_column(1)
                    .text_wrapping(TextWrapping::Wrap),
                if total > 1 {
                    StackPanel::new()
                        .grid_column(2)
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
                    .rows([
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::STAR,
                        GridLength::Auto,
                    ])
                    .row_spacing(10.0)
                    .children((
                        header,
                        content.find.controls(keys, ctx),
                        Border::new()
                            .grid_row(2)
                            .background(Color::rgb(14, 16, 20))
                            .border_brush(Color::rgb(55, 60, 68))
                            .border_thickness(1.0)
                            .corner_radius(7.0)
                            .padding(10.0)
                            .content(Grid::new().keyed_children([KeyedView::new(
                                format!("entry-{}-{offset}", self.pretty),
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
    fn inline_actions_only_resolve_visible_original_numbers_and_leave_the_cursor_alone() {
        let doc = Document::new(Snapshot::from_recent(RecentLogSnapshot {
            text: "first\nsecond\nthird".into(),
            dropped: 200,
            shortened: false,
        }));
        let mut reader = Reader::new(doc.popout_source("Events".into()).unwrap());
        reader.page.rows.remove(1);
        reader.focus = Some(0);
        for stale in [0, 199, 201, 203, usize::MAX] {
            assert_eq!(reader.target_line(Request::Line(stale)), None);
        }
        assert_eq!(reader.target_line(Request::Line(202)), Some(2));
        let open = || Ok(Box::new(Entry::new(202, "third".into(), None)));
        reader.finish_entry(2, Request::Line(202), open());
        assert_eq!(reader.detail.as_ref().unwrap().line, 202);
        reader.update_detail(Edit::Restore(Travel::Back));
        assert_eq!(reader.active_line(), Some(0));
        reader.source.snapshot.first += 1;
        reader.finish_entry(2, Request::Line(202), open());
        assert!(reader.detail.is_none());
    }

    #[test]
    fn detail_preserves_utf8_and_highlights_across_parts() {
        let text = format!("{}😀{}界end", "a".repeat(PART - 1), "b".repeat(PART - 6));
        let mut entry = Layout::new(&text, Some(PART - 1..text.len()), 0);
        assert_eq!(entry.current, 1);
        let mut joined = String::new();
        let mut highlighted = String::new();
        for i in 0..entry.parts.len() {
            entry.current = i;
            let (part, highlight) = entry.visible(&text);
            assert!(part.len() <= PART);
            joined.push_str(part);
            if let Some(range) = highlight {
                highlighted.push_str(&part[range]);
            }
        }
        assert_eq!(joined, text);
        assert_eq!(highlighted, text[PART - 1..]);
        assert_eq!(Content::new(String::new(), None).visible(), ("", None));
    }

    #[test]
    fn detail_ignores_stale_replies_and_dismisses_without_moving_the_log() {
        let mut doc = Document::new(Snapshot::new("before\ncurrent"));
        doc.selected_line = Some(1);
        let mut reader = Reader::new(doc.popout_source("Log".into()).unwrap());
        let open = || Ok(Box::new(Entry::new(1, "current".into(), None)));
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
            assert_eq!(
                reader.detail.as_ref().unwrap().content().visible().0,
                "current"
            );
            reader.update_detail(leave);
            assert!(reader.detail.is_none());
            assert_eq!(reader.active_line(), Some(1));
            assert!(!reader.history.can_back());
        }
    }
}
