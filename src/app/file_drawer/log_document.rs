use super::*;
use index::{Direction, Index, PAGE_LINES, Page, Query, Stats};
use std::{
    cell::OnceCell,
    sync::{LazyLock, Mutex},
};
use w11term::sftp::{LogChange, LogOutput, LogReport, LogVersion};

mod index;

const POLL_MS: u32 = 1500;
const LOG_FONT: &str = "Consolas";
const MUTED: Color = Color::rgb(160, 175, 190);
const MATCH: Color = Color::rgb(134, 199, 255);
const ERROR: Color = Color::rgb(255, 157, 161);
const WARNING: Color = Color::rgb(247, 203, 119);
const INFO: Color = Color::rgb(131, 211, 181);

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
    SetFollow(bool),
    Poll,
    Loaded(Result<Arc<Loaded>, String>),
    Read(Result<Option<Arc<Page>>, String>),
    Jumped(Result<Arc<Page>, String>),
}

pub struct Loaded {
    snapshot: Snapshot,
    page: Result<Arc<Page>, String>,
    change: LogChange,
}

#[derive(Clone)]
struct Snapshot {
    index: Arc<Mutex<Index>>,
    stats: Stats,
    version: LogVersion,
}

pub(super) struct Document {
    path: String,
    snapshot: Option<Snapshot>,
    output: Option<LogOutput>,
    page: Option<Arc<Page>>,
    query: Query,
    active_query: Option<Query>,
    working: bool,
    status: Option<String>,
    view: OnceCell<View>,
    timer: Option<crate::ui_timer::RetryTimer>,
    following: bool,
    jump_pending: bool,
    scroll_pending: bool,
    end: ElementRef<Grid>,
    notice: Option<String>,
    rotation: Option<&'static str>,
}

impl Document {
    pub(super) fn open(path: String) -> (Self, Operation) {
        let output = LogOutput::default();
        let operation = Operation::CaptureLog {
            path: path.clone(),
            previous: None,
            output: Some(output.clone()),
        };
        (
            Self {
                path,
                output: Some(output),
                snapshot: None,
                page: None,
                query: Query::default(),
                active_query: None,
                working: true,
                status: Some("Capturing log…".into()),
                view: OnceCell::new(),
                timer: None,
                following: false,
                jump_pending: false,
                scroll_pending: false,
                end: ElementRef::new(),
                notice: None,
                rotation: None,
            },
            operation,
        )
    }

    pub(super) fn poll(&mut self) -> Option<Operation> {
        if self.scroll_pending && self.end.request_bring_into_view() {
            self.scroll_pending = false;
        }
        let snapshot = self.snapshot.as_ref().filter(|_| !self.working)?;
        self.output = self.following.then(LogOutput::default);
        Some(Operation::CaptureLog {
            path: self.path.clone(),
            previous: Some(snapshot.version.clone()),
            output: self.output.clone(),
        })
    }

    pub(super) fn finish_capture(&mut self, reply: Result<Value, String>, request: Request<'_>) {
        let output = self.output.take();
        let response = reply.and_then(|value| {
            report(serde_json::from_value::<LogReport>(value).map_err(Into::into))
        });
        let result = match response {
            Ok(result) => result,
            Err(error) if self.snapshot.is_none() => {
                self.working = false;
                self.status = Some(error);
                self.view.take();
                return;
            }
            Err(error) => {
                self.set_notice(Some(format!("Could not check the remote log. {error}")));
                return;
            }
        };
        let initial = result.change == LogChange::Initial;
        if !initial && !self.following {
            self.set_notice(pending_notice(
                result.change,
                result.bytes,
                self.snapshot.as_ref(),
            ));
            return;
        }
        if result.change == LogChange::Unchanged {
            self.set_notice(None);
            if self.jump_pending
                && let Some(snapshot) = self.snapshot.as_ref()
            {
                let index = snapshot.index.clone();
                self.working = true;
                request.spawn(
                    move |cancel| Action::Jumped(report(read_latest(&index, cancel))),
                    Action::Jumped(Err("Log reader unavailable. Try again.".into())),
                );
            }
            return;
        }
        let Some((version, file)) = result
            .version
            .zip(output.and_then(|slot| slot.get().cloned()))
        else {
            // A paused probe can complete after follow was enabled. The next
            // check requests the bytes using the same last captured version.
            return;
        };
        self.working = true;
        if initial {
            self.status = Some("Indexing log…".into());
            self.view.take();
        }
        let previous = self.snapshot.clone();
        request.spawn(
            move |cancel| {
                let loaded = (|| {
                    let index = if result.change == LogChange::Appended {
                        let previous = previous.context("Missing the previous log state")?;
                        let mut index = previous
                            .index
                            .lock()
                            .map_err(|_| anyhow!("Log index unavailable"))?;
                        index.append(&file, version.bytes, cancel)?;
                        drop(index);
                        previous.index
                    } else {
                        Arc::new(Mutex::new(Index::build(file, cancel)?))
                    };
                    let (stats, page) = {
                        let index = index.lock().map_err(|_| anyhow!("Log index unavailable"))?;
                        let page =
                            report(index.page(index.last_page(), None, cancel).map(Arc::new));
                        (index.stats(), page)
                    };
                    Ok(Arc::new(Loaded {
                        snapshot: Snapshot {
                            index,
                            stats,
                            version,
                        },
                        page,
                        change: result.change,
                    }))
                })();
                Action::Loaded(report(loaded))
            },
            Action::Loaded(Err("Log indexing worker unavailable. Try again.".into())),
        );
    }

    fn set_notice(&mut self, notice: Option<String>) {
        if self.notice != notice {
            self.notice = notice;
            self.view.take();
        }
    }

    fn accept(&mut self, loaded: &Loaded, request: &Request<'_>) {
        let initial = self.snapshot.is_none();
        let replaced = matches!(loaded.change, LogChange::Replaced | LogChange::Truncated);
        if replaced && !self.following {
            self.set_notice(pending_notice(
                loaded.change,
                loaded.snapshot.version.bytes,
                self.snapshot.as_ref(),
            ));
            return;
        }
        self.snapshot = Some(loaded.snapshot.clone());
        self.notice = None;
        if replaced {
            self.rotation = Some(match loaded.change {
                LogChange::Truncated => "Log became shorter. Line numbering restarted.",
                _ => "Log was replaced or rewritten. Line numbering restarted.",
            });
        }
        if initial || self.following {
            match &loaded.page {
                Ok(page) => {
                    self.page = Some(page.clone());
                    self.status = None;
                    self.jump_pending = false;
                    self.scroll_pending = self.following;
                }
                Err(error) => self.status = Some(error.clone()),
            }
        }
        if initial {
            let sender = request.context.sender();
            let (pane, generation, serial) = (request.pane, request.generation, request.serial);
            let poll = move || {
                sender.send(Message::Files(FileAction::Log(
                    pane,
                    generation,
                    serial,
                    Action::Poll,
                )));
                POLL_MS
            };
            match crate::ui_timer::RetryTimer::with_next_delay(POLL_MS, poll) {
                Ok(timer) => self.timer = Some(timer),
                Err(error) => {
                    self.set_notice(Some(format!("Live log checks are unavailable. {error}")))
                }
            }
        }
    }
    pub(super) fn act(&mut self, action: Action, request: Request<'_>) {
        match action {
            Action::Query(text) if text != self.query.text => self.query.text = text,
            Action::Regex(value) if value != self.query.regex => self.query.regex = value,
            Action::MatchCase(value) if value != self.query.match_case => {
                self.query.match_case = value
            }
            Action::Query(_) | Action::Regex(_) | Action::MatchCase(_) => return,
            Action::Poll => return,
            Action::SetFollow(enabled)
                if self.following != enabled
                    && self.timer.is_some()
                    && (!enabled || !self.working) =>
            {
                self.following = enabled;
                self.jump_pending = enabled;
                if enabled {
                    request
                        .context
                        .sender()
                        .send(Message::Files(FileAction::Log(
                            request.pane,
                            request.generation,
                            request.serial,
                            Action::Poll,
                        )));
                } else {
                    self.scroll_pending = false;
                }
            }
            Action::SetFollow(_) => return,
            Action::Loaded(result) => {
                self.working = false;
                match result {
                    Ok(loaded) => self.accept(&loaded, &request),
                    Err(error) => self.status = Some(error),
                }
            }
            Action::Jumped(result) => {
                self.working = false;
                if self.following {
                    self.jump_pending = false;
                    match result {
                        Ok(page) => {
                            self.page = Some(page);
                            self.scroll_pending = true;
                            self.status = None;
                        }
                        Err(error) => self.status = Some(error),
                    }
                }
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
                let (Some(snapshot), Some(page)) = (self.snapshot.as_ref(), self.page.as_ref())
                else {
                    return;
                };
                let position = page.matched.unwrap_or(page.first);
                let operation = match action {
                    Action::FirstPage => Read::Page(0),
                    Action::PreviousPage => Read::Page(page.first.saturating_sub(PAGE_LINES)),
                    Action::NextPage => Read::Page(page.first.saturating_add(PAGE_LINES)),
                    Action::LastPage => {
                        Read::Page(snapshot.stats.lines.saturating_sub(1) / PAGE_LINES * PAGE_LINES)
                    }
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
                let index = snapshot.index.clone();
                self.following = false;
                self.jump_pending = false;
                self.scroll_pending = false;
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
                    rejected_read(),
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
                let ready = self.snapshot.is_some() && !self.working;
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
                        TextBlock::new().text("Read-only · Find searches the captured text"),
                    ),
                ];
                if let (Some(snapshot), Some(page)) = (&self.snapshot, &self.page) {
                    let previous = ready && page.first > 0;
                    let next = ready && page.first + page.lines.len() < snapshot.stats.lines;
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
                            snapshot.stats.lines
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
                                    button(
                                        if self.following {
                                            "Pause follow"
                                        } else {
                                            "Follow log"
                                        },
                                        self.timer.is_some() && (self.following || !self.working),
                                        Action::SetFollow(!self.following),
                                    ),
                                )),
                        ),
                        KeyedView::new(
                            "range",
                            TextBlock::new()
                                .automation_id("sftp-log-range")
                                .text(summary),
                        ),
                        KeyedView::new(format!("page-{}", page.first), page_view(page, &self.end)),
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
                    if snapshot.stats.long_lines != 0 {
                        fields.push(KeyedView::new(
                            "long-lines",
                            TextBlock::new()
                                .text(format!(
                                    "Search skips {} lines over 64 KiB",
                                    snapshot.stats.long_lines
                                ))
                                .text_wrapping(TextWrapping::Wrap),
                        ));
                    }
                }
                if let Some(rotation) = self.rotation {
                    fields.push(KeyedView::new(
                        "rotation",
                        TextBlock::new()
                            .automation_id("sftp-log-rotation")
                            .text(rotation)
                            .text_wrapping(TextWrapping::Wrap),
                    ));
                }
                if let Some(notice) = &self.notice {
                    fields.push(KeyedView::new(
                        "notice",
                        TextBlock::new()
                            .automation_id("sftp-log-notice")
                            .text(notice)
                            .text_wrapping(TextWrapping::Wrap),
                    ));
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
                    .title("Remote log")
                    .is_open(true)
                    .close_button_text(if self.snapshot.is_none() && self.working {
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
    fn run(self, index: &Mutex<Index>, cancel: &TransferCancel) -> Result<Option<Arc<Page>>> {
        let index = index.lock().map_err(|_| anyhow!("Log index unavailable"))?;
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

fn page_view(page: &Page, end: &ElementRef<Grid>) -> View {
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
            foreground: Some(if matched { MATCH } else { MUTED }),
            ..Default::default()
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
            StackPanel::new().children((
                RichTextBlock::new()
                    .automation_id("sftp-log-lines")
                    .automation_name("Log lines")
                    .font_family(LOG_FONT)
                    .font_size(13.0)
                    .text_wrapping(TextWrapping::NoWrap)
                    .is_text_selection_enabled(true)
                    .paragraphs(RichText::single_paragraph(text)),
                Grid::new()
                    .element_ref(end)
                    .height(1.0)
                    .width(1.0)
                    .horizontal_alignment(HorizontalAlignment::Left),
            )),
        )
}

fn pending_notice(change: LogChange, bytes: u64, snapshot: Option<&Snapshot>) -> Option<String> {
    let message = match change {
        LogChange::Appended => format!(
            "New log output ({} bytes). Follow to see it.",
            bytes.saturating_sub(snapshot?.version.bytes),
        ),
        LogChange::Truncated => {
            "The remote log became shorter. Follow to open the current log.".into()
        }
        LogChange::Replaced => {
            "The remote log was replaced or rewritten. Follow to open it.".into()
        }
        _ => return None,
    };
    Some(message)
}

fn read_latest(index: &Mutex<Index>, cancel: &TransferCancel) -> Result<Arc<Page>> {
    let index = index.lock().map_err(|_| anyhow!("Log index unavailable"))?;
    Ok(Arc::new(index.page(index.last_page(), None, cancel)?))
}

fn rejected_read() -> Action {
    Action::Read(Err("Log reader unavailable. Try again.".into()))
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
            foreground: Some(MUTED),
        });
    }
    let header = body
        .char_indices()
        .nth(80)
        .map_or(body, |(end, _)| &body[..end]);
    let tail = if let Some(severity) = SEVERITY.find(header) {
        runs.push(run(&body[..severity.start()], matched));
        let label = severity.as_str();
        let color = match label.to_ascii_lowercase().as_str() {
            "error" | "critical" | "fatal" => ERROR,
            "warning" | "warn" => WARNING,
            "info" => INFO,
            _ => MUTED,
        };
        runs.push(RichTextRun {
            foreground: Some(color),
            ..run(label, true)
        });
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
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_timestamps_and_log_levels_and_preserves_the_original_text() {
        let line = "2026-11-29T18:12:14Z gateway ERROR client timed out";
        let runs = line_runs(line, true);
        assert_eq!(
            runs.iter().map(|run| run.text.as_str()).collect::<String>(),
            line
        );
        assert_eq!(runs[0].text, "2026-11-29T18:12:14Z");
        assert_eq!(runs[0].foreground, Some(MUTED));
        assert_eq!(runs[2].text, "ERROR");
        assert_eq!(runs[2].foreground, Some(ERROR));
        assert!(runs.iter().all(|run| run.is_bold));

        for (label, color) in [("Warning", WARNING), ("INFO", INFO), ("TRACE", MUTED)] {
            let line = format!("{label} report");
            let runs = line_runs(&line, false);
            assert!(
                runs.iter()
                    .any(|run| run.text == label && run.foreground == Some(color))
            );
            assert!(
                runs.iter()
                    .any(|run| run.text == " report" && run.foreground.is_none())
            );
        }
    }
}
