use super::*;
use w11term::diagnostic_text::approval_reply_text;
use w11term::session::BookmarkRangeOutput as RangeOutput;

const UNAVAILABLE: &str = "Cannot read every bookmark. Press F5 to refresh.";
const LIMIT: &str = "Bookmarks exceed the 1 MiB clipboard limit. Narrow the search.";
const PLAIN: &str = "Copy all listed lines";
const START: &str = "Start range here";
const RANGE: &str = "Copy between bookmarks";
const SAVE_RANGE: &str = "Save bookmark range as text…";
const REVIEW_RANGE: &str = "Review bookmark range in Analysis…";
const MARKDOWN: &str = "Copy listed bookmarks as Markdown";
const SAVE: &str = "Save listed bookmarks as Markdown…";
const FILE_LIMIT: &str = "Bookmarks exceed the 32 MiB file limit. Narrow the search.";
const REVIEW: &str = "Review listed bookmarks in Analysis…";
const REVIEW_LIMIT: &str = "Bookmarks exceed the 1 MiB Analysis limit. Narrow the search.";

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Line {
    target: Target,
    key: BookmarkKey,
}

impl Line {
    fn pair(self, other: Self) -> bool {
        self.target == other.target && self.key.id != other.key.id
    }

    fn retained(self, app: &TerminalApp, scope: BookmarkScope) -> bool {
        app.bookmark_frame(scope, self.target)
            .is_some_and(|(_, _, frame)| frame.has_bookmark(self.key))
    }
}

fn range_endpoints(
    start: Option<Line>,
    selected: Option<Line>,
    listed: &[Line],
) -> Option<[Line; 2]> {
    // A chosen start always wins. Never silently export a different pair
    // just because the new filter happens to match exactly two lines.
    let [a, b] = if let Some(start) = start {
        [start, selected?]
    } else {
        listed.try_into().ok()?
    };
    a.pair(b).then_some([a, b])
}

fn line(row: &Row) -> Option<Line> {
    let CommandId::OpenScrollbackBookmark(origin, screen, key) = row.id else {
        return None;
    };
    row.enabled.then_some(Line {
        target: Target { origin, screen },
        key,
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Current,
    Listed,
    Range(RangeOutput),
    Markdown,
    SaveMarkdown,
    Review,
}

impl Format {
    fn export(self) -> Option<text_export::Subject> {
        match self {
            Self::SaveMarkdown => Some(text_export::Subject::ScrollbackBookmarks),
            Self::Range(RangeOutput::TextFile) => Some(text_export::Subject::BookmarkRange),
            _ => None,
        }
    }

    fn check_size(self, bytes: usize) -> Result<(), &'static str> {
        if self == Self::SaveMarkdown {
            if bytes > w11term::terminal::TEXT_EXPORT_LIMIT {
                return Err(FILE_LIMIT);
            }
        } else if self == Self::Review {
            if bytes > w11term::openrouter::HARD_INPUT {
                return Err(REVIEW_LIMIT);
            }
        } else if bytes > w11term::clipboard::MAX_TEXT {
            return Err(LIMIT);
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct BookmarkCopy {
    epoch: Arc<()>,
    query: String,
    lines: Arc<[Line]>,
    format: Format,
}

impl PartialEq for BookmarkCopy {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.epoch, &other.epoch)
            && self.query == other.query
            && self.format == other.format
            && self.lines == other.lines
    }
}

impl State {
    pub(in crate::app::pane_picker) fn reset_copy(&mut self) {
        self.epoch = Arc::new(());
        self.copy = None;
        self.copied = None;
    }
}

impl Picker {
    pub(in crate::app) fn bookmark_copy(&self) -> Option<Arc<BookmarkCopy>> {
        if !self.bookmark_search_ready() {
            return None;
        }
        let selected = line(self.commands.rows.get(self.selected)?)?;
        Some(Arc::new(BookmarkCopy {
            epoch: self.bookmarks.epoch.clone(),
            query: self.query.clone(),
            lines: Arc::from([selected]),
            format: Format::Current,
        }))
    }

    fn listed_bookmarks(&self) -> Option<BookmarkCopy> {
        if !self.bookmark_search_ready()
            || self.bookmarks.report.as_ref()?.incomplete
            || self.commands.rows.is_empty()
        {
            return None;
        }
        Some(BookmarkCopy {
            epoch: self.bookmarks.epoch.clone(),
            query: self.query.clone(),
            lines: self
                .commands
                .rows
                .iter()
                .map(line)
                .collect::<Option<Vec<_>>>()?
                .into(),
            format: Format::Listed,
        })
    }

    pub(in crate::app) fn bookmark_copy_options(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Mode::Commands(Search::Bookmarks(scope)) = self.mode else {
            return View::empty();
        };
        let offered = self.listed_bookmarks();
        let current = self
            .bookmark_copy()
            .filter(|r| r.lines[0].retained(app, scope));
        let endpoints = offered
            .as_ref()
            .and_then(|r| {
                range_endpoints(
                    self.bookmarks.range_start,
                    current.as_ref().map(|r| r.lines[0]),
                    &r.lines,
                )
            })
            .filter(|pair| pair.iter().all(|mark| mark.retained(app, scope)));
        View::component::<BookmarkMenu>(MenuInput {
            offered,
            current,
            endpoints,
            can_save: app.export.pending.is_none(),
            can_review: app.can_prepare_analysis(),
            sender: ctx.sender(),
        })
    }

    pub(in crate::app) fn has_bookmark_range_start(&self) -> bool {
        self.bookmarks.range_start.is_some()
    }

    pub(in crate::app) fn bookmark_range_hint(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let Mode::Commands(Search::Bookmarks(scope)) = self.mode else {
            return None;
        };
        let start = self.bookmarks.range_start?;
        let selected = self.commands.rows.get(self.selected).and_then(line);
        let caption = if start.retained(app, scope) {
            let entry = self
                .bookmarks
                .report
                .as_ref()?
                .entry(start.target, start.key)?;
            let name = entry.label.as_deref().unwrap_or(&entry.excerpt);
            let name = if name.is_empty() { "Blank line" } else { name };
            let pane = start.target.origin.pane;
            if selected.is_some_and(|mark| start.pair(mark)) {
                format!("Range start · Pane {pane} · {name}")
            } else {
                format!("Select another bookmark in pane {pane} · Start at {name}")
            }
        } else {
            "Range start expired. Clear it or choose another bookmark.".to_owned()
        };
        let epoch = self.bookmarks.epoch.clone();
        Some(
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBlock::new()
                        .text(caption)
                        .vertical_alignment(VerticalAlignment::Center)
                        .text_trimming(TextTrimming::CharacterEllipsis),
                    title_tools::button("Clear range start")
                        .grid_column(1)
                        .width(32.0)
                        .height(32.0)
                        .on_click(ctx.callback(move |_| Message::ClearBookmarkRange(epoch.clone())))
                        .content(FontIcon::new().glyph("\u{e711}"))
                        .tooltip_with(title_tools::below("Clear range start")),
                )),
        )
    }

    pub(super) fn matches_copy(&self, request: &BookmarkCopy) -> bool {
        if !self.bookmark_search_ready()
            || !Arc::ptr_eq(&self.bookmarks.epoch, &request.epoch)
            || self.query != request.query
        {
            return false;
        }
        if request.format == Format::Current {
            return self.commands.rows.get(self.selected).and_then(line)
                == request.lines.first().copied();
        }
        if matches!(request.format, Format::Range(_)) && self.bookmarks.range_start.is_some() {
            let selected = self.commands.rows.get(self.selected).and_then(line);
            return range_endpoints(self.bookmarks.range_start, selected, &[])
                .is_some_and(|pair| *request.lines == pair);
        }
        self.commands
            .rows
            .iter()
            .map(line)
            .eq(request.lines.iter().copied().map(Some))
    }
}

// Replacing a native menu while it is open retires its click handler.
// As in Find, only rebuild when the offered actions or their targets change.
struct BookmarkMenu;

#[derive(Clone)]
struct MenuInput {
    offered: Option<BookmarkCopy>,
    current: Option<Arc<BookmarkCopy>>,
    endpoints: Option<[Line; 2]>,
    can_save: bool,
    can_review: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.can_save == other.can_save
            && self.can_review == other.can_review
            && self.offered == other.offered
            && self.current == other.current
            && self.endpoints == other.endpoints
    }
}

impl Component for BookmarkMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let offered = input.offered.clone();
        let current = input.current.clone();
        let endpoints = input.endpoints;
        let can_copy_range = endpoints.is_some();
        let can_save = input.can_save;
        let can_review = input.can_review;
        title_tools::button("Bookmark copy options")
            .width(20.0)
            .height(32.0)
            .is_enabled(offered.is_some())
            .content(TextBlock::new().text("▾").tooltip_with(title_tools::below(
                "Copy, save or analyze bookmarks and ranges",
            )))
            .menu(Menu::new(
                [
                    MenuItem::item("plain", PLAIN),
                    MenuItem::item("markdown", MARKDOWN),
                    command_menu_item("save", SAVE, can_save),
                    command_menu_item("review", REVIEW, can_review),
                    MenuItem::separator("bookmark-range"),
                    command_menu_item("start", START, current.is_some()),
                    command_menu_item("range", RANGE, can_copy_range),
                    command_menu_item("save-range", SAVE_RANGE, can_copy_range && can_save),
                    command_menu_item("review-range", REVIEW_RANGE, can_copy_range && can_review),
                ],
                input.sender.callback(move |label: String| {
                    let Some(mut request) = offered.clone() else {
                        return Message::ControlIdle;
                    };
                    request.format = match label.as_str() {
                        START => {
                            return current
                                .clone()
                                .map_or(Message::ControlIdle, Message::StartBookmarkRange);
                        }
                        PLAIN => Format::Listed,
                        RANGE if can_copy_range => Format::Range(RangeOutput::Clipboard),
                        SAVE_RANGE if can_copy_range && can_save => {
                            Format::Range(RangeOutput::TextFile)
                        }
                        REVIEW_RANGE if can_copy_range && can_review => {
                            Format::Range(RangeOutput::Analysis)
                        }
                        MARKDOWN => Format::Markdown,
                        SAVE if can_save => Format::SaveMarkdown,
                        REVIEW if can_review => Format::Review,
                        _ => return Message::ControlIdle,
                    };
                    if let Format::Range(_) = request.format {
                        let Some(pair) = endpoints else {
                            return Message::ControlIdle;
                        };
                        request.lines = Arc::from(pair);
                    }
                    Message::CopyBookmark(Arc::new(request))
                }),
            ))
    }
}

struct Source {
    line: Line,
    observed: w11term::terminal::BookmarkRevision,
    label: Option<String>,
    input: mpsc::UnboundedSender<Command>,
}

fn append_line(
    output: &mut String,
    format: Format,
    index: usize,
    pane: u64,
    label: Option<&str>,
    text: &str,
) -> Result<(), &'static str> {
    if matches!(
        format,
        Format::Markdown | Format::SaveMarkdown | Format::Review
    ) {
        if index == 0 {
            output.push_str("# Scrollback bookmarks\n");
        }
        output.push_str(&format!("\n## {} · Pane {pane}", index + 1));
        if let Some(label) = label {
            output.push_str(" · ");
            // Keep names literal even if a user pasted Markdown into a label.
            for c in approval_reply_text(label).chars() {
                if c.is_ascii_punctuation() {
                    output.push('\\');
                }
                output.push(if c.is_control() { ' ' } else { c });
            }
        }
        output.push_str("\n\n");
        command_history::markdown_block(output, text);
    } else {
        if index != 0 {
            output.push_str("\r\n");
        }
        output.push_str(text);
    }
    format.check_size(output.len())
}

// One outstanding request keeps memory bounded even for a large window.
// The source order here is the picker order across all pages.
async fn collect_lines(sources: Vec<Source>, format: Format) -> Result<String, &'static str> {
    if let Format::Range(output) = format {
        let [a, b] = sources.as_slice() else {
            return Err(UNAVAILABLE);
        };
        if !a.line.pair(b.line) || !a.input.same_channel(&b.input) {
            return Err(UNAVAILABLE);
        }
        let (reply, receiver) = oneshot::channel();
        a.input
            .send(Command::ReadBookmarkRange {
                output,
                screen: a.line.target.screen,
                endpoints: [(a.line.key, a.observed), (b.line.key, b.observed)],
                reply,
            })
            .map_err(|_| UNAVAILABLE)?;
        return receiver.await.map_err(|_| UNAVAILABLE)?;
    }
    let mut output = String::new();
    for (index, source) in sources.into_iter().enumerate() {
        let Line { target, key } = source.line;
        let (reply, receiver) = oneshot::channel();
        source
            .input
            .send(Command::ReadBookmarkLine {
                screen: target.screen,
                key,
                observed: source.observed,
                reply,
            })
            .map_err(|_| UNAVAILABLE)?;
        let text = receiver.await.map_err(|_| UNAVAILABLE)??;
        append_line(
            &mut output,
            format,
            index,
            target.origin.pane,
            source.label.as_deref(),
            &text,
        )?;
    }
    Ok(output)
}

impl TerminalApp {
    pub(in crate::app) fn start_bookmark_range(
        &mut self,
        request: Arc<BookmarkCopy>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self.picker.as_ref().filter(|p| p.matches_copy(&request)) else {
            return;
        };
        let Mode::Commands(Search::Bookmarks(scope)) = picker.mode else {
            return;
        };
        let [start] = *request.lines else { return };
        if request.format != Format::Current || !start.retained(self, scope) {
            return;
        }
        let state = &mut self.picker.as_mut().unwrap().bookmarks;
        state.reset_copy();
        state.range_start = Some(start);
        self.focus_picker_input(0, ctx);
    }

    pub(in crate::app) fn clear_bookmark_range(
        &mut self,
        epoch: Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self
            .picker
            .as_mut()
            .filter(|p| p.bookmark_search_ready() && Arc::ptr_eq(&p.bookmarks.epoch, &epoch))
        else {
            return;
        };
        picker.bookmarks.reset_copy();
        picker.bookmarks.range_start = None;
        self.focus_picker_input(0, ctx);
    }

    pub(in crate::app) fn copy_bookmark_line(
        &mut self,
        request: Arc<BookmarkCopy>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self.picker.as_ref().filter(|p| p.matches_copy(&request)) else {
            return;
        };
        let Mode::Commands(Search::Bookmarks(scope)) = picker.mode else {
            return;
        };
        let sources = request
            .lines
            .iter()
            .map(|&line| {
                let entry = picker
                    .bookmarks
                    .report
                    .as_ref()?
                    .entry(line.target, line.key)?;
                let (_, live, _) = self.bookmark_frame(scope, line.target)?;
                Some(Source {
                    line,
                    observed: entry.observed,
                    label: entry.label.clone(),
                    input: live.session.input.clone(),
                })
            })
            .collect::<Option<Vec<_>>>();
        let (stop, cancelled) = oneshot::channel();
        let state = &mut self.picker.as_mut().unwrap().bookmarks;
        state.copy = Some((request.clone(), stop));
        state.copied = None;
        let rejected = Message::BookmarkCopied(request.clone(), Err(UNAVAILABLE));
        ctx.spawn_background_with_rejection(
            move |_| {
                let text = text_search::wait_for_query(
                    async {
                        tokio::time::timeout(TIMEOUT, collect_lines(sources?, request.format))
                            .await
                            .ok()
                    },
                    Some(cancelled),
                )
                .flatten()
                .unwrap_or(Err(UNAVAILABLE));
                Message::BookmarkCopied(request, text)
            },
            rejected,
        );
        self.focus_picker_input(0, ctx);
    }

    pub(in crate::app) fn bookmark_copied(
        &mut self,
        request: Arc<BookmarkCopy>,
        result: Result<String, &'static str>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self.picker.as_ref().filter(|p| {
            p.bookmarks
                .copy
                .as_ref()
                .is_some_and(|(pending, _)| Arc::ptr_eq(pending, &request))
                && p.matches_copy(&request)
        }) else {
            return;
        };
        let Mode::Commands(Search::Bookmarks(scope)) = picker.mode else {
            return;
        };
        let valid = request.lines.iter().all(|line| line.retained(self, scope));
        let status = match (result, request.format.export()) {
            (Err(error), _) => error,
            (Ok(_), _) if !valid => UNAVAILABLE,
            (Ok(text), _)
                if matches!(
                    request.format,
                    Format::Review | Format::Range(RangeOutput::Analysis)
                ) =>
            {
                let opened = if request.format == Format::Review {
                    self.review_bookmarks(text, ctx)
                } else {
                    self.review_bookmark_range(text, ctx)
                };
                if opened {
                    return;
                }
                "Finish the active review or dialog first."
            }
            (Ok(text), Some(subject)) => {
                if self.export.pending.is_some() {
                    "Another export is in progress. Try again when it finishes."
                } else {
                    self.begin_text_export(
                        subject,
                        move |file| std::io::Write::write_all(file, text.as_bytes()),
                        ctx,
                    );
                    "Saving bookmarks…"
                }
            }
            (Ok(text), None) => match w11term::clipboard::write(&text) {
                Err(_) => "Could not copy bookmarked text.",
                Ok(_) if request.format == Format::Current => "Bookmarked line copied",
                Ok(_) if request.format == Format::Listed => "Listed lines copied",
                Ok(_) if request.format == Format::Range(RangeOutput::Clipboard) => {
                    "Bookmark range copied"
                }
                Ok(_) => "Bookmarks copied as Markdown",
            },
        };
        let state = &mut self.picker.as_mut().unwrap().bookmarks;
        state.copy = None;
        state.copied = Some((request, status));
    }

    pub(in crate::app) fn finish_bookmark_export(
        &mut self,
        subject: text_export::Subject,
        message: &'static str,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let Some((request, _)) = picker.bookmarks.copied.as_ref() else {
            return;
        };
        if request.format.export() == Some(subject) && picker.matches_copy(request) {
            picker.bookmarks.copied = Some((request.clone(), message));
            self.focus_picker_input(0, ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pulldown_cmark::{Event, Parser, Tag};

    #[test]
    fn markdown_keeps_names_and_pane_ids_literal_and_fences_untrusted_output() {
        let mut out = String::new();
        append_line(
            &mut out,
            Format::Markdown,
            0,
            8,
            Some("[note](https://example.test)"),
            "  test\n```\n![image](file:x)",
        )
        .unwrap();
        append_line(&mut out, Format::Markdown, 1, 2, None, "Ω").unwrap();
        assert!(out.starts_with("# Scrollback bookmarks\n\n## 1 · Pane 8 · \\[note\\]"));
        assert!(out.ends_with("## 2 · Pane 2\n\n```text\nΩ\n```\n"));
        let mut blocks = 0;
        for event in Parser::new(&out) {
            match event {
                Event::Start(Tag::Link { .. } | Tag::Image { .. }) => {
                    panic!("active Markdown in bookmark")
                }
                Event::Start(Tag::CodeBlock(_)) => blocks += 1,
                _ => {}
            }
        }
        assert_eq!(blocks, 2);
    }

    #[test]
    fn clipboard_budget_includes_line_endings_and_markdown() {
        let large = "x".repeat(w11term::clipboard::MAX_TEXT - 3);
        let mut plain = String::new();
        append_line(&mut plain, Format::Listed, 0, 4, Some("omit"), &large).unwrap();
        append_line(&mut plain, Format::Listed, 1, 9, None, "x").unwrap();
        assert_eq!(plain, format!("{large}\r\nx"));
        assert_eq!(
            append_line(&mut plain, Format::Listed, 2, 4, None, "x"),
            Err(LIMIT)
        );
        assert_eq!(
            append_line(&mut String::new(), Format::Markdown, 0, 4, None, &large),
            Err(LIMIT)
        );
    }

    #[test]
    fn review_includes_pane_numbers_and_labels_with_its_own_input_limit() {
        let mut preview = String::new();
        for (index, pane) in [5, 2].into_iter().enumerate() {
            append_line(
                &mut preview,
                Format::Review,
                index,
                pane,
                Some("Log"),
                "Ready",
            )
            .unwrap();
        }
        assert!(preview.contains("## 1 · Pane 5 · Log"));
        assert!(preview.contains("## 2 · Pane 2 · Log"));
        assert_eq!(preview.matches("```text\nReady\n```").count(), 2);
        let limit = w11term::openrouter::HARD_INPUT;
        assert!(Format::Review.check_size(limit).is_ok());
        assert_eq!(Format::Review.check_size(limit + 1), Err(REVIEW_LIMIT));
    }

    #[test]
    fn markdown_file_accepts_a_larger_selection_than_the_clipboard() {
        let mut output = String::new();
        let text = "z".repeat(w11term::clipboard::MAX_TEXT / 2);
        for i in 0..2 {
            append_line(&mut output, Format::SaveMarkdown, i, 4, None, &text).unwrap();
        }
        assert_eq!(Format::Markdown.check_size(output.len()), Err(LIMIT));
        let limit = w11term::terminal::TEXT_EXPORT_LIMIT;
        assert_eq!(Format::SaveMarkdown.check_size(limit), Ok(()));
        assert_eq!(Format::SaveMarkdown.check_size(limit + 1), Err(FILE_LIMIT));
    }

    #[test]
    fn selected_range_overrides_the_filter_even_when_it_hides_the_start() {
        let (pane, _) = super::super::tests::fixture(5);
        let (other, _) = super::super::tests::fixture(7);
        let mark = |id| Line {
            target: pane.target,
            key: BookmarkKey { id, row: 2 },
        };
        let [a, b, c] = [mark(1), mark(2), mark(3)];
        let elsewhere = Line {
            target: other.target,
            ..c
        };
        assert!(range_endpoints(None, Some(a), &[a, b]) == Some([a, b]));
        assert!(range_endpoints(None, Some(a), &[a, b, c]).is_none());
        assert!(range_endpoints(Some(c), Some(a), &[a, b]) == Some([c, a]));
        assert!(range_endpoints(Some(c), Some(b), &[b]) == Some([c, b]));
        for selected in [None, Some(c), Some(elsewhere)] {
            assert!(range_endpoints(Some(c), selected, &[a, b]).is_none());
        }
    }

    #[test]
    fn menu_keeps_the_same_targets_across_renders_but_expires_on_refresh() {
        let (fixture, _) = super::super::tests::fixture(5);
        let make = |id| Line {
            target: fixture.target,
            key: BookmarkKey { id, row: 2 },
        };
        let original = BookmarkCopy {
            epoch: Arc::new(()),
            query: "rollout".into(),
            lines: Arc::from([make(2), make(3)]),
            format: Format::Listed,
        };
        let mut next = original.clone();
        next.lines = Arc::from([make(2), make(3)]);
        assert!(next == original);
        next.lines = Arc::from([make(3), make(2)]);
        assert!(next != original);
        next.lines = original.lines.clone();
        next.epoch = Arc::new(());
        assert!(next != original);
    }

    #[tokio::test]
    async fn bookmark_range_is_one_read_on_one_pane_and_never_combines_sessions() {
        let (pane, mut rx) = super::super::tests::fixture(5);
        let (other, mut other_rx) = super::super::tests::fixture(7);
        let source = |request: &Request, id| Source {
            line: Line {
                target: request.target,
                key: BookmarkKey {
                    id,
                    row: id as isize,
                },
            },
            input: request.input.clone(),
            observed: Default::default(),
            label: None,
        };
        for lines in [
            vec![source(&pane, 1)],
            vec![source(&pane, 1), source(&other, 2)],
            vec![source(&pane, 1), source(&pane, 1)],
            vec![source(&pane, 1), source(&pane, 2), source(&pane, 3)],
        ] {
            assert_eq!(
                collect_lines(lines, Format::Range(RangeOutput::Clipboard)).await,
                Err(UNAVAILABLE)
            );
        }
        assert!(rx.try_recv().is_err() && other_rx.try_recv().is_err());
        let task = tokio::spawn(collect_lines(
            vec![source(&pane, 9), source(&pane, 4)],
            Format::Range(RangeOutput::TextFile),
        ));
        let Some(Command::ReadBookmarkRange {
            endpoints,
            output,
            reply,
            ..
        }) = rx.recv().await
        else {
            panic!()
        };
        assert_eq!(endpoints.map(|(key, _)| key.id), [9, 4]);
        assert_eq!(output, RangeOutput::TextFile);
        reply.send(Ok("earlier\r\nmiddle\r\nlater".into())).unwrap();
        assert_eq!(task.await.unwrap().unwrap(), "earlier\r\nmiddle\r\nlater");
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn a_stale_second_bookmark_discards_the_first_result() {
        let (request, mut rx) = super::super::tests::fixture(5);
        let sources = [8, 3].map(|id| Source {
            line: Line {
                target: request.target,
                key: BookmarkKey { id, row: 2 },
            },
            input: request.input.clone(),
            observed: Default::default(),
            label: None,
        });
        let task = tokio::spawn(collect_lines(sources.into(), Format::Listed));
        for (id, result) in [(8, Ok("first".into())), (3, Err("changed"))] {
            let Some(Command::ReadBookmarkLine {
                key,
                observed,
                reply,
                ..
            }) = rx.recv().await
            else {
                panic!()
            };
            assert_eq!(key.id, id);
            assert_eq!(observed, Default::default());
            reply.send(result).unwrap();
        }
        assert_eq!(task.await.unwrap(), Err("changed"));
    }
}
