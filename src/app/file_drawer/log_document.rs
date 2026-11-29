use super::*;
use index::{Direction, Index, PAGE_LINES, Page, Query};
use std::{cell::OnceCell, fs::File, sync::LazyLock};

mod index;

#[derive(Clone)]
pub enum Action {
    Query(String),
    Regex(bool),
    MatchCase(bool),
    Find,
    PreviousMatch,
    NextMatch,
    FirstPage,
    PreviousPage,
    NextPage,
    LastPage,
    Loaded(Result<Arc<Loaded>, String>),
    Read(Result<Option<Arc<Page>>, String>),
}

pub struct Loaded {
    index: Arc<Index>,
    page: Arc<Page>,
}

pub(super) struct Document {
    pub(super) output: Arc<File>,
    path: String,
    index: Option<Arc<Index>>,
    page: Option<Arc<Page>>,
    query: Query,
    active_query: Option<Query>,
    working: bool,
    status: Option<String>,
    view: OnceCell<View>,
}

impl Document {
    pub(super) fn new(path: String) -> Result<Self> {
        Ok(Self {
            output: Arc::new(
                tempfile::tempfile().context("Could not create the local log snapshot")?,
            ),
            path,
            index: None,
            page: None,
            query: Query::default(),
            active_query: None,
            working: true,
            status: Some("Capturing log snapshot…".into()),
            view: OnceCell::new(),
        })
    }

    pub(super) fn finish_capture(&mut self, reply: Result<Value, String>, request: Request<'_>) {
        self.view.take();
        if let Err(error) = reply {
            self.status = Some(error);
            self.working = false;
            return;
        }
        self.status = Some("Indexing log snapshot…".into());
        let output = self.output.clone();
        request.spawn(
            move |cancel| {
                let loaded = (|| {
                    let index = Arc::new(Index::build(output, cancel)?);
                    let page = Arc::new(index.page(index.last_page(), None, cancel)?);
                    Ok(Arc::new(Loaded { index, page }))
                })();
                Action::Loaded(report(loaded))
            },
            Action::Loaded(Err(
                "Log indexing worker unavailable. Reopen the log to try again.".into(),
            )),
        );
    }

    pub(super) fn act(&mut self, action: Action, request: Request<'_>) {
        match action {
            Action::Query(text) if text != self.query.text => self.query.text = text,
            Action::Regex(value) if value != self.query.regex => self.query.regex = value,
            Action::MatchCase(value) if value != self.query.match_case => {
                self.query.match_case = value
            }
            Action::Query(_) | Action::Regex(_) | Action::MatchCase(_) => return,
            Action::Loaded(result) => {
                self.working = false;
                self.status = match result {
                    Ok(loaded) => {
                        self.index = Some(loaded.index.clone());
                        self.page = Some(loaded.page.clone());
                        None
                    }
                    Err(error) => Some(error),
                };
            }
            Action::Read(result) => {
                self.working = false;
                self.status = match result {
                    Ok(Some(page)) => {
                        let status = page
                            .matched
                            .map(|line| format!("Match on line {}", line + 1));
                        self.page = Some(page);
                        status
                    }
                    Ok(None) => Some("No other matching line in this snapshot".into()),
                    Err(error) => Some(error),
                };
            }
            _ if self.working => return,
            action => {
                let (Some(index), Some(page)) = (self.index.clone(), self.page.as_ref()) else {
                    return;
                };
                let position = page.matched.unwrap_or(page.first);
                let operation = match action {
                    Action::FirstPage => Read::Page(0),
                    Action::PreviousPage => Read::Page(page.first.saturating_sub(PAGE_LINES)),
                    Action::NextPage => Read::Page(page.first.saturating_add(PAGE_LINES)),
                    Action::LastPage => Read::Page(index.last_page()),
                    Action::Find if !self.query.text.is_empty() => {
                        let query = self.query.clone();
                        self.active_query = Some(query.clone());
                        Read::Find(query, Direction::First, 0)
                    }
                    Action::PreviousMatch | Action::NextMatch => {
                        let Some(query) = self
                            .active_query
                            .clone()
                            .filter(|query| query == &self.query)
                        else {
                            return;
                        };
                        let direction = if matches!(action, Action::PreviousMatch) {
                            Direction::Previous
                        } else {
                            Direction::Next
                        };
                        Read::Find(query, direction, position)
                    }
                    _ => return,
                };
                self.working = true;
                self.status = Some(
                    match operation {
                        Read::Page(_) => "Reading page…",
                        Read::Find(..) => "Searching whole snapshot…",
                    }
                    .into(),
                );
                request.spawn(
                    move |cancel| Action::Read(report(operation.run(&index, cancel))),
                    Action::Read(Err("Log reader unavailable. Try again.".into())),
                );
            }
        }
        self.view.take();
    }

    pub(super) fn dialog(
        &self,
        pane: u64,
        generation: u64,
        serial: u64,
        ssh: &SshOptions,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        self.view
            .get_or_init(|| {
                let dispatch =
                    move |action| Message::Files(FileAction::Log(pane, generation, serial, action));
                let button = |label: &'static str, enabled, action: Action| {
                    Button::new()
                        .is_enabled(enabled)
                        .on_click(context.callback(move |_| dispatch(action.clone())))
                        .content(label)
                };
                let ready = self.index.is_some() && !self.working;
                let source = format!("{}@{}:{} · {}", ssh.user, ssh.host, ssh.port, self.path);
                let mut fields = vec![
                    KeyedView::new(
                        "source",
                        TextBlock::new()
                            .automation_id("sftp-log-source")
                            .text(source)
                            .text_wrapping(TextWrapping::Wrap)
                            .is_text_selection_enabled(true),
                    ),
                    KeyedView::new(
                        "scope",
                        TextBlock::new()
                            .text("Read-only snapshot · Find searches the captured file"),
                    ),
                ];
                if let (Some(index), Some(page)) = (&self.index, &self.page) {
                    let previous = ready && page.first > 0;
                    let next = ready && page.first + page.lines.len() < index.lines;
                    let more_matches = ready
                        && page.matched.is_some()
                        && self.active_query.as_ref() == Some(&self.query);
                    let summary = if page.lines.is_empty() {
                        "Empty log".to_owned()
                    } else {
                        format!(
                            "Lines {}–{} of {}",
                            page.first + 1,
                            page.first + page.lines.len(),
                            index.lines
                        )
                    };
                    fields.extend([
                        KeyedView::new(
                            "query",
                            TextBox::new()
                                .automation_name("Find in log snapshot")
                                .placeholder_text("Find in log snapshot")
                                .text(&self.query.text)
                                .on_text_changed(
                                    context.callback(move |value| dispatch(Action::Query(value))),
                                ),
                        ),
                        KeyedView::new(
                            "search",
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .spacing(6.0)
                                .children((
                                    CheckBox::new()
                                        .is_checked(self.query.regex)
                                        .on_is_checked_changed(
                                            context.callback(move |value| {
                                                dispatch(Action::Regex(value))
                                            }),
                                        )
                                        .content("Regex"),
                                    CheckBox::new()
                                        .is_checked(self.query.match_case)
                                        .on_is_checked_changed(context.callback(move |value| {
                                            dispatch(Action::MatchCase(value))
                                        }))
                                        .content("Match case"),
                                    button(
                                        "Find",
                                        ready && !self.query.text.is_empty(),
                                        Action::Find,
                                    ),
                                )),
                        ),
                        KeyedView::new(
                            "matches",
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .spacing(6.0)
                                .children((
                                    button("Previous match", more_matches, Action::PreviousMatch),
                                    button("Next match", more_matches, Action::NextMatch),
                                )),
                        ),
                        KeyedView::new(
                            "range",
                            TextBlock::new()
                                .automation_id("sftp-log-range")
                                .text(summary),
                        ),
                        KeyedView::new(format!("page-{}", page.first), page_view(page)),
                        KeyedView::new(
                            "navigation",
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .spacing(6.0)
                                .children((
                                    button("First page", previous, Action::FirstPage),
                                    button("Previous page", previous, Action::PreviousPage),
                                    button("Next page", next, Action::NextPage),
                                    button("Last page", next, Action::LastPage),
                                )),
                        ),
                    ]);
                    if index.long_lines != 0 {
                        fields.push(KeyedView::new(
                            "long-lines",
                            TextBlock::new()
                                .text(format!(
                                    "Search skips {} lines over 64 KiB",
                                    index.long_lines
                                ))
                                .text_wrapping(TextWrapping::Wrap),
                        ));
                    }
                }
                if let Some(status) = &self.status {
                    fields.push(KeyedView::new(
                        "status",
                        TextBlock::new()
                            .automation_id("sftp-log-status")
                            .text(status)
                            .text_wrapping(TextWrapping::Wrap),
                    ));
                }
                ContentDialog::new()
                    .title("Log snapshot")
                    .is_open(true)
                    .close_button_text(if self.index.is_none() && self.working {
                        "Cancel capture"
                    } else {
                        "Close log"
                    })
                    .on_closed(context.callback(move |_| {
                        Message::Files(FileAction::ClosePreview(pane, generation, serial))
                    }))
                    .content(
                        StackPanel::new()
                            .min_width(300.0)
                            .spacing(8.0)
                            .keyed_children(fields),
                    )
            })
            .clone()
    }
}

pub(super) struct Request<'a> {
    pub(super) pane: u64,
    pub(super) generation: u64,
    pub(super) serial: u64,
    pub(super) cancel: TransferCancel,
    pub(super) context: &'a ComponentContext<TerminalApp>,
}

impl Request<'_> {
    fn spawn(
        self,
        work: impl FnOnce(&TransferCancel) -> Action + Send + 'static,
        rejected: Action,
    ) {
        let Self {
            pane,
            generation,
            serial,
            cancel,
            context,
        } = self;
        context.spawn_background_with_rejection(
            move |_| Message::Files(FileAction::Log(pane, generation, serial, work(&cancel))),
            Message::Files(FileAction::Log(pane, generation, serial, rejected)),
        );
    }
}

enum Read {
    Page(usize),
    Find(Query, Direction, usize),
}

impl Read {
    fn run(self, index: &Index, cancel: &TransferCancel) -> Result<Option<Arc<Page>>> {
        let page = match self {
            Self::Page(line) => index.page(line, None, cancel)?,
            Self::Find(query, direction, line) => {
                let Some(hit) = index.find(&query, direction, line, cancel)? else {
                    if matches!(direction, Direction::First) {
                        anyhow::bail!("No matching line in this snapshot");
                    }
                    return Ok(None);
                };
                index.page(hit.saturating_sub(2), Some(hit), cancel)?
            }
        };
        Ok(Some(Arc::new(page)))
    }
}

fn report<T>(result: Result<T>) -> Result<T, String> {
    result.map_err(|error| format!("{error:#}"))
}

fn page_view(page: &Page) -> View {
    let mut text = Vec::with_capacity(page.lines.len() * 3);
    for (offset, line) in page.lines.iter().enumerate() {
        if offset != 0 {
            text.push(RichTextInline::LineBreak);
        }
        let number = page.first + offset;
        let matched = page.matched == Some(number);
        text.push(RichTextInline::Run(RichTextRun {
            text: format!("{:>7}  ", number + 1),
            is_bold: matched,
            is_italic: false,
        }));
        text.extend(
            line_runs(line, matched)
                .into_iter()
                .map(RichTextInline::Run),
        );
    }
    ScrollViewer::new()
        .max_height(320.0)
        .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
        .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
        .content(
            RichTextBlock::new()
                .automation_id("sftp-log-lines")
                .automation_name("Log lines")
                .font_size(13.0)
                .text_wrapping(TextWrapping::NoWrap)
                .is_text_selection_enabled(true)
                .paragraphs(RichText::single_paragraph(text)),
        )
}

fn line_runs(line: &str, matched: bool) -> Vec<RichTextRun> {
    static TIMESTAMP: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"^\[?(?:\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}",
            r"(?:[.,]\d+)?(?:Z|[+-]\d{2}:?\d{2})?",
            r"|[A-Z][a-z]{2}\s+\d{1,2}\s+\d{2}:\d{2}:\d{2})\]?"
        ))
        .unwrap()
    });
    static SEVERITY: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)\b(trace|debug|info|warn(?:ing)?|error|critical|fatal)\b").unwrap()
    });
    let time_end = TIMESTAMP.find(line).map_or(0, |timestamp| timestamp.end());
    let body = &line[time_end..];
    let mut runs = Vec::with_capacity(4);
    if time_end != 0 {
        runs.push(RichTextRun {
            text: line[..time_end].to_owned(),
            is_bold: matched,
            is_italic: true,
        });
    }
    let header = body
        .char_indices()
        .nth(80)
        .map_or(body, |(end, _)| &body[..end]);
    let tail = if let Some(severity) = SEVERITY.find(header) {
        runs.push(run(&body[..severity.start()], matched));
        runs.push(run(severity.as_str(), true));
        &body[severity.end()..]
    } else {
        body
    };
    runs.push(run(tail, matched));
    runs
}

fn run(text: &str, is_bold: bool) -> RichTextRun {
    RichTextRun {
        text: text.to_owned(),
        is_bold,
        is_italic: false,
    }
}
