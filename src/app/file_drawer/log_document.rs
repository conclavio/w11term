use super::*;
use crate::app::log_index::{Direction, Index, LINE_LIMIT, MatchLines, PAGE_LINES, Page, Stats};
use crate::app::log_results::{self, Cursor};
use crate::app::log_text::{self, Query, TimestampFormat};
use crate::app::text_export::LogSaveKind;
use chrono::{DateTime, Utc};
use std::{
    cell::OnceCell,
    io::{self, BufWriter, Write},
    num::NonZeroUsize,
    sync::Mutex,
};
use w11term::{
    diagnostic_text::safe_text,
    sftp::{LogChange, LogOutput, LogReport, LogVersion},
    ssh::health::log_snapshot::{Clock, Header, context::MatchContext, text::log_line},
};

const POLL_MS: u32 = 1500;

mod navigation;
mod pause;
use crate::app::log_navigation::Travel;
use navigation::{History, Location};

#[derive(Clone)]
pub enum Action {
    Library(saved_searches::Action),
    Query(String),
    Regex(bool),
    MatchCase(bool),
    WholeWord(bool),
    LocalTimestamps(bool),
    Submit(crate::input::LogNavigation),
    Find { previous: bool },
    ShowMatchResults,
    CloseMatchResults,
    ExpandGaps(bool),
    MatchResultsPage(bool),
    MatchResultsReady(Result<Arc<ListedMatches>, String>),
    OpenMatchResult(usize),
    Save(LogSaveKind),
    CopyEntry,
    MoveToWindow(Arc<Page>, TimestampFormat),
    ReviewEntry(Arc<Page>, NonZeroUsize, TimestampFormat),
    ExportWriting(LogSaveKind, Arc<()>),
    ExportFinished(Option<String>),
    LineInput(String),
    GoToLine,
    TimeInput(String),
    GoToTime,
    PreviousMatch,
    NextMatch,
    FirstPage,
    PreviousPage,
    NextPage,
    LastPage,
    Back,
    Forward,
    SetFollow(bool),
    TogglePause(Arc<()>),
    Poll,
    Loaded(Result<Arc<Loaded>, String>),
    Read(Result<Option<ReadPage>, String>),
    Jumped(Result<Arc<Page>, String>),
}

pub struct Loaded {
    snapshot: Snapshot,
    page: Result<Arc<Page>, String>,
    change: LogChange,
    pause: Option<pause::Outcome>,
}

#[derive(Clone)]
struct Snapshot {
    index: Arc<Mutex<Index>>,
    stats: Stats,
    version: LogVersion,
}

/// The detached reader owns the local capture after the Files preview closes.
/// No remote handle, follow timer or transfer cancellation token goes with it.
pub(in crate::app) struct ReaderCapture {
    pub(in crate::app) path: String,
    pub(in crate::app) index: Arc<Mutex<Index>>,
    pub(in crate::app) stats: Stats,
    pub(in crate::app) page: Arc<Page>,
    pub(in crate::app) focus: Option<usize>,
    pub(in crate::app) timestamps: TimestampFormat,
    pub(in crate::app) query: Option<Query>,
}

/// Only the local, already indexed capture crosses into the analysis tab.
/// Its preview is retired before another follow poll can append to the index.
pub(in crate::app) struct ReviewCapture {
    pub(in crate::app) path: String,
    pub(in crate::app) index: Arc<Mutex<Index>>,
    pub(in crate::app) stats: Stats,
    pub(in crate::app) page: Arc<Page>,
    pub(in crate::app) number: NonZeroUsize,
    pub(in crate::app) timestamps: TimestampFormat,
}

pub struct ListedMatches {
    matches: Arc<Matches>,
    page: log_results::Page,
}

struct Matches {
    lines: MatchLines,
    pattern: regex::Regex,
    gaps: Arc<log_results::Gaps>,
}

pub(super) struct Document {
    path: String,
    snapshot: Option<Snapshot>,
    output: Option<LogOutput>,
    follow_capture_cancel: Option<TransferCancel>,
    page: Option<Arc<Page>>,
    opening: LogStart,
    history: History,
    line_input: String,
    time_input: String,
    selected_line: Option<usize>,
    query: Query,
    library: saved_searches::LogLibrary,
    active_query: Option<Query>,
    match_list: Option<Arc<ListedMatches>>,
    show_match_list: bool,
    gaps_open: bool,
    timestamps: TimestampFormat,
    working: bool,
    saving: Option<Arc<()>>,
    export_status: Option<String>,
    status: Option<String>,
    view: OnceCell<View>,
    timer: Option<crate::ui_timer::RetryTimer>,
    following: bool,
    pause: pause::Watch,
    jump_pending: bool,
    scroll_pending: bool,
    end: ElementRef<Grid>,
    notice: Option<String>,
    rotation: Option<&'static str>,
}

impl Drop for Document {
    fn drop(&mut self) {
        if let Some(cancel) = &self.follow_capture_cancel {
            cancel.cancel();
        }
    }
}

impl Document {
    pub(super) fn opened_path(&self) -> Option<&str> {
        self.page.as_ref().map(|_| self.path.as_str())
    }

    pub(super) fn open(path: String, opening: LogStart) -> (Self, Operation) {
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
                follow_capture_cancel: None,
                snapshot: None,
                page: None,
                opening,
                history: History::default(),
                line_input: opening.line().map(|n| n.to_string()).unwrap_or_default(),
                time_input: String::new(),
                selected_line: None,
                query: Query::default(),
                library: saved_searches::LogLibrary::default(),
                active_query: None,
                match_list: None,
                show_match_list: false,
                gaps_open: false,
                timestamps: TimestampFormat::default(),
                working: true,
                saving: None,
                export_status: None,
                status: Some("Capturing log…".into()),
                view: OnceCell::new(),
                timer: None,
                following: false,
                pause: pause::Watch::default(),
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
        self.follow_capture_cancel = self.following.then(TransferCancel::default);
        Some(Operation::CaptureLog {
            path: self.path.clone(),
            previous: Some(snapshot.version.clone()),
            output: self.output.clone(),
        })
    }

    pub(super) fn follow_capture_cancel(&self) -> Option<&TransferCancel> {
        self.follow_capture_cancel.as_ref()
    }

    pub(super) fn finish_capture(&mut self, reply: Result<Value, String>, request: Request<'_>) {
        let output = self.output.take();
        if self
            .follow_capture_cancel
            .take()
            .is_some_and(|cancel| cancel.is_cancelled())
        {
            return;
        }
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
        let opening_line = if initial { self.opening.line() } else { None };
        let rule = self.pause.rule.clone();
        request.spawn(
            move |cancel| {
                let loaded = (|| {
                    let (index, first_new) = if result.change == LogChange::Appended {
                        let previous = previous.context("Missing the previous log state")?;
                        let mut index = previous
                            .index
                            .lock()
                            .map_err(|_| anyhow!("Log index unavailable"))?;
                        let first = index.complete_lines();
                        index.append(&file, version.bytes, cancel)?;
                        drop(index);
                        (previous.index, first)
                    } else {
                        (Arc::new(Mutex::new(Index::build(file, cancel)?)), 0)
                    };
                    let (stats, page, pause) = {
                        let index = index.lock().map_err(|_| anyhow!("Log index unavailable"))?;
                        let page = report(opening_page(&index, opening_line, cancel).map(Arc::new));
                        let pause = rule.and_then(|rule| rule.check(&index, first_new));
                        (index.stats(), page, pause)
                    };
                    Ok(Arc::new(Loaded {
                        snapshot: Snapshot {
                            index,
                            stats,
                            version,
                        },
                        page,
                        pause,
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

    fn clear_match_list(&mut self) {
        self.gaps_open = false;
        self.match_list = None;
        self.show_match_list = false;
    }

    fn read_match_list(
        &mut self,
        snapshot: Snapshot,
        previous: Option<(Arc<Matches>, Cursor)>,
        request: Request<'_>,
    ) {
        let query = self.query.clone();
        let timestamps = self.timestamps;
        self.pause_follow();
        self.show_match_list = true;
        self.working = true;
        self.status = Some("Reading matching lines…".into());
        request.spawn(
            move |cancel| {
                Action::MatchResultsReady(report(
                    ListedMatches::read(&snapshot, &query, timestamps, previous, cancel)
                        .map(Arc::new),
                ))
            },
            Action::MatchResultsReady(Err(
                "Log search results worker unavailable. Try again.".into()
            )),
        );
    }

    fn accept(&mut self, loaded: &Loaded, request: &Request<'_>, events: &w11term::events::Events) {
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
            // Only the first snapshot honors the hint. Future appends and rotations follow the end.
            let requested = if initial { self.opening.line() } else { None };
            match &loaded.page {
                Ok(page) => {
                    self.page = Some(page.clone());
                    self.selected_line = opening_target(requested, loaded.snapshot.stats.lines);
                    self.status = requested.map(|number| {
                        if self.selected_line.is_some() {
                            format!("Showing line {number}")
                        } else {
                            format!("Line {number} is unavailable in this snapshot. Showing the end of the file.")
                        }
                    });
                    self.jump_pending = false;
                    self.scroll_pending = self.following;
                }
                Err(error) => self.status = Some(error.clone()),
            }
            if let Some(outcome) = &loaded.pause
                && let Some(line) = self.apply_pause(outcome)
            {
                events.record_log_match(
                    request.generation,
                    w11term::events::LogMatchSource::Sftp,
                    line,
                );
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
                Ok(timer) => {
                    self.timer = Some(timer);
                    // The initial page is already the latest. Start with the
                    // normal delta poll, without a second full capture.
                    if self.opening == LogStart::Follow && self.page.is_some() {
                        self.following = true;
                        self.scroll_pending = true;
                    }
                }
                Err(error) => {
                    self.set_notice(Some(format!("Live log checks are unavailable. {error}")))
                }
            }
        }
    }
    pub(super) fn act(
        &mut self,
        action: Action,
        events: &w11term::events::Events,
        request: Request<'_>,
    ) {
        use crate::input::LogNavigation;
        let action = match action {
            Action::Library(action) => {
                let (pane, generation, serial) = (request.pane, request.generation, request.serial);
                let selection =
                    self.library
                        .update(action, &self.query, request.context, move |a| {
                            Message::Files(FileAction::Log(
                                pane,
                                generation,
                                serial,
                                Action::Library(a),
                            ))
                        });
                self.view.take();
                let Some(query) = selection.filter(|query| query != &self.query) else {
                    return;
                };
                self.pause.clear();
                self.clear_match_list();
                self.query = query;
                if self.following || self.working || self.jump_pending {
                    return;
                }
                Action::Find { previous: false }
            }
            Action::Submit(navigation) if !self.working && self.snapshot.is_some() => {
                match navigation {
                    LogNavigation::Back => Action::Back,
                    LogNavigation::Forward => Action::Forward,
                    LogNavigation::Find { previous } if self.has_current_match() => {
                        self.show_match_list = false;
                        if previous {
                            Action::PreviousMatch
                        } else {
                            Action::NextMatch
                        }
                    }
                    LogNavigation::Find { previous } => Action::Find { previous },
                    LogNavigation::Line if !self.line_input.trim().is_empty() => Action::GoToLine,
                    LogNavigation::Time if !self.time_input.trim().is_empty() => Action::GoToTime,
                    _ => return,
                }
            }
            Action::Submit(_) => return,
            action => action,
        };
        match action {
            Action::ExportWriting(kind, ticket) => {
                if !self
                    .saving
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &ticket))
                {
                    return;
                }
                self.export_status = Some(match kind {
                    LogSaveKind::Snapshot => "Saving log snapshot…".into(),
                    LogSaveKind::BookmarkedSnapshot(_) => {
                        "Saving log snapshot and bookmark…".into()
                    }
                    LogSaveKind::Matches | LogSaveKind::MatchContext => {
                        "Saving log matches…".into()
                    }
                });
            }
            Action::ExportFinished(status) => {
                self.saving = None;
                self.export_status = status;
            }
            Action::Query(text) if text != self.query.text => {
                self.pause.clear();
                self.clear_match_list();
                self.query.text = text;
            }
            Action::Regex(value) if value != self.query.regex => {
                self.pause.clear();
                self.clear_match_list();
                self.query.regex = value;
            }
            Action::MatchCase(value) if value != self.query.match_case => {
                self.pause.clear();
                self.clear_match_list();
                self.query.match_case = value;
            }
            Action::WholeWord(value) if value != self.query.whole_word => {
                self.pause.clear();
                self.clear_match_list();
                self.query.whole_word = value;
            }
            Action::Query(_) | Action::Regex(_) | Action::MatchCase(_) | Action::WholeWord(_) => {
                return;
            }
            Action::LineInput(text) if text != self.line_input => self.line_input = text,
            Action::LineInput(_) => return,
            Action::TimeInput(text) if text != self.time_input => {
                self.time_input = text;
            }
            Action::TimeInput(_) => return,
            Action::LocalTimestamps(local)
                if !self.working && local != (self.timestamps == TimestampFormat::Windows) =>
            {
                self.pause.clear();
                self.timestamps = if local {
                    TimestampFormat::Windows
                } else {
                    TimestampFormat::Server
                };
                self.active_query = None;
                self.history.new_search();
                self.clear_match_list();
                self.status = None;
                if let Some(page) = &mut self.page {
                    Arc::make_mut(page).matched = None;
                }
                self.scroll_pending = self.following;
            }
            Action::LocalTimestamps(_) => return,
            Action::Poll => return,
            Action::TogglePause(ticket) if self.following => {
                if self.pause.rule.is_some() || (!self.working && !self.jump_pending) {
                    self.pause.toggle(&ticket, &self.query, self.timestamps);
                }
            }
            Action::TogglePause(_) => return,
            Action::SetFollow(enabled)
                if self.following != enabled
                    && self.timer.is_some()
                    && (!enabled || !self.working) =>
            {
                if enabled {
                    self.pause.clear();
                    self.history = History::default();
                    self.following = true;
                    self.jump_pending = true;
                    self.clear_match_list();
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
                    self.pause_follow();
                }
            }
            Action::SetFollow(_) => return,
            Action::Loaded(result) => {
                self.working = false;
                match result {
                    Ok(loaded) => self.accept(&loaded, &request, events),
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
                            self.selected_line = None;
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
                    Ok(Some(ReadPage {
                        page,
                        target,
                        from,
                        travel,
                    })) => {
                        let destination = self.history.location(&page, target);
                        self.history.commit(from, travel, destination);
                        let status = target
                            .map(|line| format!("Showing line {}", line + 1))
                            .or_else(|| {
                                page.matched
                                    .map(|line| format!("Match on line {}", line + 1))
                            });
                        self.page = Some(page);
                        self.selected_line = target;

                        status
                    }
                    Ok(None) => Some("No other matching line in this snapshot".into()),
                    Err(error) => Some(error),
                };
            }
            Action::MatchResultsReady(result) => {
                self.working = false;
                self.status = None;
                if self.show_match_list {
                    match result {
                        Ok(list) => self.match_list = Some(list),
                        Err(error) => self.status = Some(error),
                    }
                }
            }
            Action::ExpandGaps(open) if self.show_match_list => self.gaps_open = open,
            _ if self.working => return,
            Action::CloseMatchResults => {
                self.show_match_list = false;
                self.status = self
                    .page
                    .as_ref()
                    .and_then(|page| page.matched)
                    .map(|line| format!("Match on line {}", line + 1));
            }
            Action::ShowMatchResults if self.has_current_match() || self.match_list.is_some() => {
                if self.match_list.is_some() {
                    self.show_match_list = true;
                    self.status = None;
                } else if let Some(snapshot) = self.snapshot.clone() {
                    self.read_match_list(snapshot, None, request);
                }
            }
            Action::MatchResultsPage(forward) if self.show_match_list => {
                if let Some((snapshot, list)) = self.snapshot.clone().zip(self.match_list.as_ref())
                    && let Some(cursor) = list.page.adjacent(forward)
                {
                    self.read_match_list(snapshot, Some((list.matches.clone(), cursor)), request);
                }
            }
            action => {
                let (Some(snapshot), Some(page)) = (self.snapshot.as_ref(), self.page.as_ref())
                else {
                    return;
                };
                let index = snapshot.index.clone();
                let position = page.matched.unwrap_or(page.first);
                let from = self.history.location(page, self.selected_line);
                let travel = match action {
                    Action::Back => Travel::Back,
                    Action::Forward => Travel::Forward,
                    _ => Travel::Visit,
                };
                let operation = match action {
                    Action::Back | Action::Forward if self.can_travel() => {
                        let active = self.active_query.as_ref().filter(|q| *q == &self.query);
                        let Some(read) = self.history.destination(travel, active) else {
                            return;
                        };
                        read
                    }
                    Action::FirstPage => Read::Page(0),
                    Action::PreviousPage => Read::Page(page.first.saturating_sub(PAGE_LINES)),
                    Action::NextPage => Read::Page(page.first.saturating_add(PAGE_LINES)),
                    Action::LastPage => {
                        Read::Page(snapshot.stats.lines.saturating_sub(1) / PAGE_LINES * PAGE_LINES)
                    }
                    Action::GoToLine => {
                        let line =
                            match log_text::line_index(&self.line_input, 0, snapshot.stats.lines) {
                                Ok(line) => line,
                                Err(error) => {
                                    self.status = Some(error);
                                    self.view.take();
                                    return;
                                }
                            };
                        Read::Line(line)
                    }
                    Action::GoToTime => {
                        let time = match log_text::parse_time(&self.time_input) {
                            Ok(time) => time,
                            Err(error) => {
                                self.status = Some(error);
                                self.view.take();
                                return;
                            }
                        };
                        Read::AtTime(time, snapshot.version.bytes)
                    }
                    Action::Find { previous } if !self.query.text.is_empty() => {
                        let query = self.query.clone();
                        if self.active_query.as_ref() != Some(&query) {
                            self.history.new_search();
                        }
                        self.active_query = Some(query.clone());
                        self.clear_match_list();
                        if let Some(page) = &mut self.page {
                            Arc::make_mut(page).matched = None;
                        }
                        Read::Find(
                            query,
                            if previous {
                                Direction::Last
                            } else {
                                Direction::First
                            },
                            0,
                        )
                    }
                    Action::OpenMatchResult(index) if self.show_match_list => {
                        let Some(list) = &self.match_list else { return };
                        let Some(cursor) = list.page.cursor(index) else {
                            return;
                        };
                        self.show_match_list = false;
                        Read::Matched(cursor.line, list.matches.pattern.clone())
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
                self.read(operation, index, request, from, travel);
            }
        }
        self.view.take();
    }

    fn pause_follow(&mut self) {
        self.pause.clear();
        self.following = false;
        self.jump_pending = false;
        self.scroll_pending = false;
        if let Some(cancel) = &self.follow_capture_cancel {
            cancel.cancel();
        }
    }

    fn read(
        &mut self,
        operation: Read,
        index: Arc<Mutex<Index>>,
        request: Request<'_>,
        from: Location,
        travel: Travel,
    ) {
        let timestamps = self.timestamps;
        self.pause_follow();
        self.working = true;
        self.status = Some(
            match operation {
                Read::Page(_) | Read::Line(_) | Read::Matched(..) | Read::RevisitMatch(..) => {
                    "Reading page…"
                }
                Read::AtTime(..) => "Looking up log timestamp…",
                Read::Find(..) => "Searching whole snapshot…",
            }
            .into(),
        );
        request.spawn(
            move |cancel| {
                Action::Read(report(
                    operation.run(&index, timestamps, cancel, from, travel),
                ))
            },
            rejected_read(),
        );
    }

    fn can_travel(&self) -> bool {
        self.snapshot.is_some()
            && self.page.is_some()
            && !self.working
            && !self.show_match_list
            && !self.following
    }

    fn can_detach(&self) -> bool {
        self.can_travel()
            && self.saving.is_none()
            && self
                .page
                .as_ref()
                .is_some_and(|page| !page.lines.is_empty())
    }

    fn reader_capture(
        &self,
        page: Arc<Page>,
        timestamps: TimestampFormat,
    ) -> Option<ReaderCapture> {
        if !self.can_detach()
            || !Arc::ptr_eq(&page, self.page.as_ref()?)
            || self.timestamps != timestamps
        {
            return None;
        }
        let snapshot = self.snapshot.as_ref()?;
        let focus = self.copyable_entry().map(|(n, _)| n.get() - 1);
        let query = (self.has_current_match() && focus.is_some() && focus == page.matched)
            .then(|| self.query.clone());
        Some(ReaderCapture {
            path: self.path.clone(),
            index: snapshot.index.clone(),
            stats: snapshot.stats,
            page,
            focus,
            timestamps,
            query,
        })
    }

    pub(super) fn move_to_window(
        &mut self,
        endpoint: String,
        page: Arc<Page>,
        timestamps: TimestampFormat,
        ctx: &ComponentContext<TerminalApp>,
    ) -> bool {
        let Some(capture) = self.reader_capture(page, timestamps) else {
            return false;
        };
        if capture.open_reader(endpoint, ctx) {
            return true;
        }
        self.set_notice(Some(
            "Could not open a new window. The log is still here.".into(),
        ));
        false
    }

    pub(super) fn navigation_buttons(
        &self,
        pane: u64,
        generation: u64,
        serial: u64,
    ) -> crate::input::NavigationButtons {
        use crate::input::{LogNavigation, NavigationButtons, Shortcut};
        if !self.can_travel() {
            return NavigationButtons::default();
        }
        let submit = |direction| Shortcut::SubmitFileLog(pane, generation, serial, direction);
        NavigationButtons {
            back: self.history.can_back().then(|| submit(LogNavigation::Back)),
            forward: self
                .history
                .can_forward()
                .then(|| submit(LogNavigation::Forward)),
        }
    }

    fn has_current_match(&self) -> bool {
        !self.working
            && self
                .page
                .as_ref()
                .is_some_and(|page| page.matched.is_some())
            && self.active_query.as_ref() == Some(&self.query)
    }

    fn can_save(&self, kind: LogSaveKind) -> bool {
        !self.working
            && self.saving.is_none()
            && match kind {
                LogSaveKind::Snapshot => self.snapshot.is_some(),
                LogSaveKind::BookmarkedSnapshot(line) => self
                    .copyable_entry()
                    .is_some_and(|(selected, _)| selected == line),
                LogSaveKind::Matches | LogSaveKind::MatchContext => {
                    self.has_current_match() || (self.show_match_list && self.match_list.is_some())
                }
            }
    }

    fn copyable_entry(&self) -> Option<(NonZeroUsize, &str)> {
        if self.working || self.following || self.show_match_list {
            return None;
        }
        let page = self.page.as_ref()?;
        let line = self.selected_line.or(page.matched)?;
        let text = page.lines.get(line.checked_sub(page.first)?)?;
        Some((NonZeroUsize::new(line + 1)?, text))
    }

    pub(super) fn review_capture(
        &mut self,
        page: Arc<Page>,
        number: NonZeroUsize,
        timestamps: TimestampFormat,
        busy: bool,
    ) -> Option<ReviewCapture> {
        if !Arc::ptr_eq(&page, self.page.as_ref()?)
            || self.copyable_entry()?.0 != number
            || self.timestamps != timestamps
            || self.saving.is_some()
        {
            return None;
        }
        if busy {
            self.status =
                Some("Wait for the current OpenRouter request to finish, then try again.".into());
            self.view.take();
            return None;
        }
        let snapshot = self.snapshot.as_ref()?;
        Some(ReviewCapture {
            path: self.path.clone(),
            index: snapshot.index.clone(),
            stats: snapshot.stats,
            page,
            number,
            timestamps,
        })
    }

    pub(super) fn copy_entry(&mut self, endpoint: &str) {
        if let Some((number, text)) = self.copyable_entry() {
            let text = self.timestamps.for_line(text);
            self.status = Some(log_text::copy_entry(
                endpoint,
                &format!("SFTP {}", self.path),
                None,
                number.get(),
                &text,
            ));
            self.view.take();
        }
    }

    pub(super) fn capture_export(
        &mut self,
        endpoint: String,
        kind: LogSaveKind,
    ) -> Option<LogExport> {
        if !self.can_save(kind) {
            return None;
        }
        let snapshot = self.snapshot.clone()?;
        // Reserve this export immediately, but keep the WinUI ContentDialog
        // and the invoking button stable while the native picker takes focus.
        // The writer sends ExportWriting once the picker has returned.
        let ticket = Arc::new(());
        self.saving = Some(ticket.clone());
        Some(LogExport {
            ticket,
            endpoint,
            path: self.path.clone(),
            snapshot,
            search: (!kind.is_snapshot()).then(|| MatchSearch {
                query: self.query.clone(),
                timestamps: self.timestamps,
                with_context: kind == LogSaveKind::MatchContext,
            }),
        })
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
                    let button = match action {
                        Action::Back => Button::new().automation_name("Back in log"),
                        Action::Forward => Button::new().automation_name("Forward in log"),
                        Action::ReviewEntry(..) => {
                            Button::new().automation_name(log_text::REVIEW_ENTRY)
                        }
                        _ => Button::new(),
                    };
                    button
                        .is_enabled(enabled)
                        .on_click(context.callback(move |_| dispatch(action.clone())))
                        .content(label)
                };
                let save = |kind: LogSaveKind| {
                    button(kind.label(), self.can_save(kind), Action::Save(kind))
                };
                let icon_button = |label, glyph, enabled, action: Action| {
                    crate::app::title_tools::button(label)
                        .is_enabled(enabled)
                        .on_click(context.callback(move |_| dispatch(action.clone())))
                        .content(FontIcon::new().glyph(glyph))
                };
                let ready = self.snapshot.is_some() && !self.working;
                let source = format!("{}@{}:{} · {}", ssh.user, ssh.host, ssh.port, self.path);
                let mut fields = vec![
                    KeyedView::new(
                        "source",
                        Grid::new()
                            .columns([GridLength::Star(1.0), GridLength::Auto])
                            .column_spacing(8.0)
                            .children((
                                TextBlock::new()
                                    .automation_id("sftp-log-source")
                                    .text(source)
                                    .text_wrapping(TextWrapping::Wrap)
                                    .is_text_selection_enabled(true),
                                StackPanel::new()
                                    .grid_column(1)
                                    .orientation(Orientation::Horizontal)
                                    .spacing(6.0)
                                    .children((
                                        self.page
                                            .as_ref()
                                            .filter(|_| !self.following && !self.show_match_list)
                                            .map(|page| {
                                                button(
                                                    "Move to window",
                                                    self.can_detach(),
                                                    Action::MoveToWindow(
                                                        page.clone(),
                                                        self.timestamps,
                                                    ),
                                                )
                                            })
                                            .unwrap_or_else(View::empty),
                                        save(LogSaveKind::Snapshot),
                                    )),
                            )),
                    ),
                    KeyedView::new(
                        "scope",
                        TextBlock::new()
                            .text(self.pause.label())
                            .text_wrapping(TextWrapping::Wrap),
                    ),
                ];
                if let (Some(snapshot), Some(page)) = (&self.snapshot, &self.page) {
                    let previous = ready && page.first > 0;
                    let next = ready && page.first + page.lines.len() < snapshot.stats.lines;
                    let more_matches = ready && self.has_current_match();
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
                            "timestamps",
                            CheckBox::new()
                                .is_enabled(ready)
                                .is_checked(self.timestamps == TimestampFormat::Windows)
                                .on_is_checked_changed(context.callback(move |value| {
                                    dispatch(Action::LocalTimestamps(value))
                                }))
                                .content("Windows local timestamps"),
                        ),
                        KeyedView::new(
                            "query",
                            self.query_view(
                                &self.query.text,
                                self.following,
                                ready && !self.jump_pending,
                                context,
                                dispatch,
                            ),
                        ),
                        KeyedView::new(
                            "search",
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .spacing(6.0)
                                .children((
                                    CheckBox::new()
                                        .min_width(0.0)
                                        .is_checked(self.query.regex)
                                        .on_is_checked_changed(
                                            context.callback(move |value| {
                                                dispatch(Action::Regex(value))
                                            }),
                                        )
                                        .content("Regex"),
                                    CheckBox::new()
                                        .min_width(0.0)
                                        .is_checked(self.query.match_case)
                                        .on_is_checked_changed(context.callback(move |value| {
                                            dispatch(Action::MatchCase(value))
                                        }))
                                        .content("Match case"),
                                    CheckBox::new()
                                        .min_width(0.0)
                                        .is_checked(self.query.whole_word)
                                        .on_is_checked_changed(context.callback(move |value| {
                                            dispatch(Action::WholeWord(value))
                                        }))
                                        .content("Whole word"),
                                    save(LogSaveKind::Matches),
                                )),
                        ),
                    ]);
                    if let Some(panel) = self
                        .library
                        .panel(&self.query, context, move |a| dispatch(Action::Library(a)))
                    {
                        fields.push(KeyedView::new("saved-searches", panel));
                    }
                    if self.show_match_list {
                        fields.push(KeyedView::new(
                            "back-to-log",
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .spacing(6.0)
                                .children((
                                    button("Back to log", ready, Action::CloseMatchResults),
                                    save(LogSaveKind::MatchContext),
                                )),
                        ));
                        if let Some(list) = &self.match_list {
                            fields.push(KeyedView::new(
                                "matching-lines",
                                list.page.view(
                                    log_results::PageState {
                                        count: list.matches.lines.len(),
                                        dropped: 0,
                                        idle: ready,
                                        gaps_open: self.gaps_open,
                                    },
                                    context.callback(move |expanded| {
                                        dispatch(Action::ExpandGaps(expanded))
                                    }),
                                    move |index| dispatch(Action::OpenMatchResult(index)),
                                    move |forward| dispatch(Action::MatchResultsPage(forward)),
                                    context,
                                ),
                            ));
                        } else if ready {
                            fields.push(KeyedView::new(
                                "retry-list",
                                button("Retry", more_matches, Action::ShowMatchResults),
                            ));
                        }
                    } else {
                        fields.extend([
                            KeyedView::new(
                                "matches",
                                StackPanel::new()
                                    .orientation(Orientation::Horizontal)
                                    .spacing(6.0)
                                    .children((
                                        icon_button(
                                            "Previous match",
                                            "\u{e76b}",
                                            more_matches,
                                            Action::PreviousMatch,
                                        ),
                                        icon_button(
                                            "Next match",
                                            "\u{e76c}",
                                            more_matches,
                                            Action::NextMatch,
                                        ),
                                        button(
                                            if self.match_list.is_some() {
                                                "Back to matches"
                                            } else {
                                                "Show matches"
                                            },
                                            more_matches || (ready && self.match_list.is_some()),
                                            Action::ShowMatchResults,
                                        ),
                                        button(
                                            if self.following {
                                                "Pause follow"
                                            } else {
                                                "Follow log"
                                            },
                                            self.timer.is_some()
                                                && (self.following || !self.working),
                                            Action::SetFollow(!self.following),
                                        ),
                                    )),
                            ),
                            KeyedView::new(
                                "range",
                                log_text::line_navigation(
                                    &summary,
                                    "sftp-log-range",
                                    crate::input::FILE_LOG_LINE_TAG,
                                    &self.line_input,
                                    ready && snapshot.stats.lines != 0,
                                    context.callback(move |text| dispatch(Action::LineInput(text))),
                                    context.callback(move |_| dispatch(Action::GoToLine)),
                                ),
                            ),
                            KeyedView::new(
                                "time-navigation",
                                log_text::time_navigation(
                                    crate::input::FILE_LOG_TIME_TAG,
                                    &self.time_input,
                                    ready && snapshot.stats.lines != 0,
                                    context.callback(move |text| dispatch(Action::TimeInput(text))),
                                    context.callback(move |_| dispatch(Action::GoToTime)),
                                ),
                            ),
                            KeyedView::new(
                                format!("page-{}-{:?}", page.first, self.selected_line),
                                page_view(page, self.timestamps, self.selected_line, &self.end),
                            ),
                            KeyedView::new(
                                "navigation",
                                StackPanel::new()
                                    .orientation(Orientation::Horizontal)
                                    .spacing(6.0)
                                    .children((
                                        button(
                                            "Back",
                                            self.can_travel() && self.history.can_back(),
                                            Action::Back,
                                        ),
                                        button(
                                            "Forward",
                                            self.can_travel() && self.history.can_forward(),
                                            Action::Forward,
                                        ),
                                        icon_button(
                                            "First page",
                                            "\u{e892}",
                                            previous,
                                            Action::FirstPage,
                                        ),
                                        icon_button(
                                            "Previous page",
                                            "\u{e76b}",
                                            previous,
                                            Action::PreviousPage,
                                        ),
                                        icon_button(
                                            "Next page",
                                            "\u{e76c}",
                                            next,
                                            Action::NextPage,
                                        ),
                                        icon_button(
                                            "Last page",
                                            "\u{e893}",
                                            next,
                                            Action::LastPage,
                                        ),
                                    )),
                            ),
                        ]);
                        if let Some((line, _)) = self.copyable_entry() {
                            let kind = LogSaveKind::BookmarkedSnapshot(line);
                            fields.push(KeyedView::new(
                                "copy-entry",
                                StackPanel::new()
                                    .orientation(Orientation::Horizontal)
                                    .spacing(6.0)
                                    .keyed_children([
                                        KeyedView::new(
                                            "copy",
                                            button(
                                                if page.selection_clipped {
                                                    "Copy shortened entry"
                                                } else {
                                                    "Copy log entry"
                                                },
                                                true,
                                                Action::CopyEntry,
                                            ),
                                        ),
                                        KeyedView::new(
                                            "explain",
                                            // Modal content cannot host Reactor tooltips.
                                            button(
                                                "Explain…",
                                                self.saving.is_none(),
                                                Action::ReviewEntry(
                                                    page.clone(),
                                                    line,
                                                    self.timestamps,
                                                ),
                                            ),
                                        ),
                                        KeyedView::new(
                                            "bookmark",
                                            icon_button(
                                                kind.label(),
                                                "\u{e728}",
                                                self.can_save(kind),
                                                Action::Save(kind),
                                            ),
                                        ),
                                    ]),
                            ));
                        }
                    }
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
                if let Some(status) = &self.export_status {
                    fields.push(KeyedView::new(
                        "export-status",
                        TextBlock::new()
                            .automation_id("sftp-log-export-status")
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

impl ListedMatches {
    fn read(
        snapshot: &Snapshot,
        query: &Query,
        timestamps: TimestampFormat,
        previous: Option<(Arc<Matches>, Cursor)>,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        let index = snapshot
            .index
            .lock()
            .map_err(|_| anyhow!("Log index unavailable"))?;
        let (matches, first) = if let Some(previous) = previous {
            previous
        } else {
            let pattern = query.compile()?;
            let mut lines = MatchLines::new(snapshot.stats.lines);
            let mut gaps = log_results::Gaps::tracker();
            index.visit_prefix(snapshot.version.bytes, cancel, |line, bytes, clipped| {
                if clipped {
                    gaps.interrupt();
                    return Ok(());
                }
                if !pattern.is_match(&timestamps.for_line(&String::from_utf8_lossy(bytes))) {
                    return Ok(());
                }
                ensure!(
                    line <= snapshot.stats.lines,
                    "The log changed during search"
                );
                lines.insert(line - 1);
                gaps.record(line, bytes);
                Ok(())
            })?;
            let line = lines.first().context("No matching line in this snapshot")?;
            (
                Arc::new(Matches {
                    lines,
                    pattern,
                    gaps: log_results::Gaps::finish(gaps, |_| 0),
                }),
                Cursor {
                    index: 0,
                    line,
                    byte: 0,
                },
            )
        };
        let page = log_results::Page::read(
            first,
            matches.gaps.clone(),
            |current, forward| {
                current.adjacent(forward, |_| {
                    matches
                        .lines
                        .adjacent(current.line, forward)
                        .map(|line| (line, 0))
                })
            },
            |cursors| {
                let mut rows = Vec::with_capacity(cursors.len());
                for &cursor in cursors {
                    let line = cursor.line;
                    index.visit_lines(
                        line..line + 1,
                        LINE_LIMIT,
                        cancel,
                        |_, bytes, clipped| {
                            ensure!(!clipped, "A matching log line was shortened");
                            let decoded = String::from_utf8_lossy(bytes);
                            let text = timestamps.for_line(&decoded);
                            let hit = matches
                                .pattern
                                .find(&text)
                                .context("The matching log line is unavailable")?;
                            rows.push(log_results::Row::new(cursor, &text, hit.start()));
                            Ok(())
                        },
                    )?;
                }
                Ok(rows)
            },
        )?;
        Ok(Self { matches, page })
    }
}

pub(super) struct LogExport {
    pub(super) ticket: Arc<()>,
    endpoint: String,
    path: String,
    snapshot: Snapshot,
    search: Option<MatchSearch>,
}

struct MatchSearch {
    query: Query,
    timestamps: TimestampFormat,
    with_context: bool,
}

impl LogExport {
    pub(super) fn write(self, output: impl Write) -> io::Result<()> {
        self.write_capture(BufWriter::new(output))
            .map_err(io::Error::other)
    }

    fn write_capture(self, mut output: impl Write) -> Result<()> {
        // Appends can extend this same temporary file after the dialog opens.
        // Read only the prefix captured at the click.
        let index = self
            .snapshot
            .index
            .lock()
            .map_err(|_| anyhow!("Log index unavailable"))?;
        if let Some(search) = &self.search {
            self.write_matches(&mut output, &index, search)?;
        } else {
            Header::write_sftp_preamble(&mut output, &self.endpoint, &self.path)?;
            let bytes = self.snapshot.version.bytes;
            let mut body = index.reader_prefix(bytes)?;
            ensure!(
                io::copy(&mut body, &mut output)? == bytes,
                "The captured log became shorter"
            );
        }
        output.flush()?;
        Ok(())
    }

    fn write_matches(
        &self,
        mut output: impl Write,
        index: &Index,
        search: &MatchSearch,
    ) -> Result<()> {
        let clock = match search.timestamps {
            TimestampFormat::Windows => Clock::Windows,
            TimestampFormat::Server => Clock::Original,
        };
        let title = if search.with_context {
            "w11term SSH log matches with context"
        } else {
            "w11term SSH log matches"
        };
        writeln!(output, "{title}")?;
        writeln!(output, "SSH {}", safe_text(&self.endpoint))?;
        writeln!(output, "SFTP log {}", safe_text(&self.path))?;
        writeln!(
            output,
            "Captured {} lines · {} bytes",
            self.snapshot.stats.lines, self.snapshot.version.bytes,
        )?;
        writeln!(output, "{}", clock.label())?;
        writeln!(
            output,
            "Search · {} · {}",
            search.query.mode_label(),
            search.query.case_label(),
        )?;
        writeln!(output, "Query {}", safe_text(&search.query.text))?;
        if self.snapshot.stats.long_lines != 0 {
            writeln!(
                output,
                "Search skipped {} lines over 64 KiB",
                self.snapshot.stats.long_lines
            )?;
        }
        let pattern = search.query.compile()?;
        let cancel = TransferCancel::default();
        if search.with_context {
            let mut context = MatchContext::new(&mut output)?;
            index.visit_prefix(
                self.snapshot.version.bytes,
                &cancel,
                |line, bytes, clipped| {
                    let decoded = String::from_utf8_lossy(bytes);
                    let displayed = search.timestamps.for_line(&decoded);
                    let matched = !clipped && pattern.is_match(&displayed);
                    let text = log_line(displayed.as_bytes());
                    context.push(line, &text, matched, clipped)?;
                    Ok(())
                },
            )?;
        } else {
            writeln!(output, "\nLine\tText")?;
            index.visit_matching_prefix(
                self.snapshot.version.bytes,
                &pattern,
                search.timestamps,
                &cancel,
                |line, text| {
                    writeln!(output, "{line}\t{text}")?;
                    Ok(())
                },
            )?;
        }
        Ok(())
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
    Line(usize),
    AtTime(DateTime<Utc>, u64),
    Matched(usize, regex::Regex),
    RevisitMatch(usize, Query),
    Find(Query, Direction, usize),
}

#[derive(Clone)]
pub struct ReadPage {
    page: Arc<Page>,
    target: Option<usize>,
    from: Location,
    travel: Travel,
}

impl Read {
    fn run(
        self,
        index: &Mutex<Index>,
        timestamps: TimestampFormat,
        cancel: &TransferCancel,
        from: Location,
        travel: Travel,
    ) -> Result<Option<ReadPage>> {
        let index = index.lock().map_err(|_| anyhow!("Log index unavailable"))?;
        let (page, target) = match self {
            Self::Page(line) => (index.page(line, None, cancel)?, None),
            Self::Line(line) => (line_page(&index, line, cancel)?, Some(line)),
            Self::AtTime(time, end) => {
                let (line, _) = w11term::ssh::health::log_snapshot::time_lookup::find_entry(
                    &mut index.reader_prefix(end)?,
                    time,
                    cancel,
                )?;
                (line_page(&index, line, cancel)?, Some(line))
            }
            Self::Matched(line, pattern) => (
                index.matched_page(line, &pattern, timestamps, cancel)?,
                None,
            ),
            Self::RevisitMatch(line, query) => (
                index.matched_page(line, &query.compile()?, timestamps, cancel)?,
                None,
            ),
            Self::Find(query, direction, line) => {
                let pattern = query.compile()?;
                let Some(hit) = index.find(&pattern, direction, line, timestamps, cancel)? else {
                    if matches!(direction, Direction::First | Direction::Last) {
                        anyhow::bail!("No matching line in this snapshot");
                    }
                    return Ok(None);
                };
                (index.matched_page(hit, &pattern, timestamps, cancel)?, None)
            }
        };
        Ok(Some(ReadPage {
            page: Arc::new(page),
            target,
            from,
            travel,
        }))
    }
}

fn report<T>(result: Result<T>) -> Result<T, String> {
    result.map_err(|error| format!("{error:#}"))
}

fn page_view(
    page: &Page,
    timestamps: TimestampFormat,
    selected_line: Option<usize>,
    end: &ElementRef<Grid>,
) -> View {
    ScrollViewer::new()
        .max_height(320.0)
        .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
        .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
        .content(
            StackPanel::new().children((
                log_text::view(
                    "Log lines",
                    "sftp-log-lines",
                    page.first,
                    page.displayed(timestamps),
                    selected_line.or(page.matched),
                ),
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

fn line_page(index: &Index, line: usize, cancel: &TransferCancel) -> Result<Page> {
    index.page(
        line.saturating_sub(log_text::LINE_CONTEXT),
        Some(line),
        cancel,
    )
}

fn opening_target(requested: Option<NonZeroUsize>, lines: usize) -> Option<usize> {
    requested
        .filter(|number| number.get() <= lines)
        .map(|n| n.get() - 1)
}

fn opening_page(
    index: &Index,
    requested: Option<NonZeroUsize>,
    cancel: &TransferCancel,
) -> Result<Page> {
    match opening_target(requested, index.stats().lines) {
        Some(line) => line_page(index, line, cancel),
        None => index.page(index.last_page(), None, cancel),
    }
}

fn read_latest(index: &Mutex<Index>, cancel: &TransferCancel) -> Result<Arc<Page>> {
    let index = index.lock().map_err(|_| anyhow!("Log index unavailable"))?;
    Ok(Arc::new(index.page(index.last_page(), None, cancel)?))
}

fn rejected_read() -> Action {
    Action::Read(Err("Log reader unavailable. Try again.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sha2::{Digest, Sha256};

    fn log_snapshot(preview_cancel: &TransferCancel) -> Result<Snapshot> {
        let bytes = b"ready\n";
        let mut file = tempfile::tempfile()?;
        file.write_all(bytes)?;
        let index = Index::build(Arc::new(file), preview_cancel)?;
        let digest: [u8; 32] = Sha256::digest(bytes).into();
        Ok(Snapshot {
            stats: index.stats(),
            index: Arc::new(Mutex::new(index)),
            version: serde_json::from_value(json!({
                "bytes": bytes.len(),
                "head": digest,
                "tail": digest,
            }))?,
        })
    }

    #[test]
    fn only_the_current_paused_preview_can_move_its_local_index() -> Result<()> {
        let cancel = TransferCancel::default();
        let snapshot = log_snapshot(&cancel)?;
        let page = Arc::new(snapshot.index.lock().unwrap().page(0, None, &cancel)?);
        let (mut doc, _) = Document::open("test.log".into(), LogStart::Page(None));
        doc.page = Some(page.clone());
        doc.snapshot = Some(snapshot.clone());
        let clock = doc.timestamps;
        let capture = |doc: &Document| doc.reader_capture(page.clone(), clock);
        assert!(capture(&doc).is_none());
        doc.working = false;
        assert!(
            doc.reader_capture(Arc::new((*page).clone()), clock)
                .is_none()
        );
        assert!(
            doc.reader_capture(page.clone(), TimestampFormat::Server)
                .is_none()
        );
        doc.following = true;
        assert!(capture(&doc).is_none());
        doc.following = false;
        doc.show_match_list = true;
        assert!(capture(&doc).is_none());
        doc.show_match_list = false;
        doc.saving = Some(Arc::new(()));
        assert!(capture(&doc).is_none());
        doc.saving = None;
        let unselected = capture(&doc).unwrap();
        assert_eq!(unselected.focus, None);
        doc.selected_line = Some(0);
        let selected = capture(&doc).unwrap();
        assert_eq!(selected.focus, Some(0));
        assert!(Arc::ptr_eq(&snapshot.index, &selected.index));
        drop(doc);
        cancel.cancel();
        assert_eq!(
            selected
                .index
                .lock()
                .unwrap()
                .page(0, None, &Default::default())?
                .lines,
            ["ready"]
        );
        Ok(())
    }

    #[test]
    fn mouse_buttons_stay_with_the_paused_file_and_its_position() -> Result<()> {
        use crate::input::{LogNavigation, NavigationButtons, Shortcut};
        let cancel = TransferCancel::default();
        let snapshot = log_snapshot(&cancel)?;
        let (mut doc, _) = Document::open("test.log".into(), LogStart::Page(None));
        doc.page = Some(Arc::new(snapshot.index.lock().unwrap().page(
            0,
            Some(0),
            &cancel,
        )?));
        doc.snapshot = Some(snapshot);
        doc.history
            .commit(Location::Page(0), Travel::Visit, Location::Line(0));
        assert_eq!(
            doc.navigation_buttons(5, 2, 9),
            NavigationButtons::default()
        );
        doc.working = false;
        assert_eq!(
            doc.navigation_buttons(5, 2, 9).back,
            Some(Shortcut::SubmitFileLog(5, 2, 9, LogNavigation::Back))
        );
        doc.following = true;
        assert_eq!(
            doc.navigation_buttons(5, 2, 9),
            NavigationButtons::default()
        );
        doc.following = false;
        doc.show_match_list = true;
        assert_eq!(
            doc.navigation_buttons(5, 2, 9),
            NavigationButtons::default()
        );
        doc.show_match_list = false;
        doc.history
            .commit(Location::Line(0), Travel::Back, Location::Page(0));
        assert_eq!(
            doc.navigation_buttons(5, 2, 9),
            NavigationButtons {
                back: None,
                forward: Some(Shortcut::SubmitFileLog(5, 2, 9, LogNavigation::Forward))
            }
        );
        Ok(())
    }

    #[test]
    fn only_the_still_highlighted_paused_sftp_page_can_be_reviewed() -> Result<()> {
        let cancel = TransferCancel::default();
        let snapshot = log_snapshot(&cancel)?;
        let page = Arc::new(snapshot.index.lock().unwrap().page(0, Some(0), &cancel)?);
        let other = Arc::new(snapshot.index.lock().unwrap().page(0, Some(0), &cancel)?);
        let (mut doc, _) = Document::open("test.log".into(), LogStart::Page(None));
        doc.page = Some(page.clone());
        doc.snapshot = Some(snapshot);
        doc.selected_line = Some(0);
        doc.working = false;
        let number = NonZeroUsize::MIN;
        let clock = doc.timestamps;
        let capture = |doc: &mut Document| doc.review_capture(page.clone(), number, clock, false);
        assert!(doc.review_capture(other, number, clock, false).is_none());
        assert!(
            doc.review_capture(page.clone(), number, clock, true)
                .is_none()
        );
        assert!(doc.status.as_deref().unwrap().contains("OpenRouter"));
        doc.following = true;
        assert!(capture(&mut doc).is_none());
        doc.following = false;
        doc.show_match_list = true;
        assert!(capture(&mut doc).is_none());
        doc.show_match_list = false;
        doc.selected_line = None;
        assert!(capture(&mut doc).is_none());
        doc.selected_line = Some(0);
        let frozen = capture(&mut doc).unwrap();
        drop(doc);
        assert_eq!(
            frozen.index.lock().unwrap().page(0, None, &cancel)?.lines,
            ["ready"]
        );
        Ok(())
    }

    #[test]
    fn opening_a_diagnostic_reads_the_requested_page_or_falls_back_to_the_end() -> Result<()> {
        let cancel = TransferCancel::default();
        let mut file = tempfile::tempfile()?;
        for i in 1..=PAGE_LINES + 3 {
            writeln!(file, "row {i}")?;
        }
        let index = Index::build(Arc::new(file), &cancel)?;
        let selected = opening_page(&index, NonZeroUsize::new(2), &cancel)?;
        assert_eq!(selected.first, 0);
        assert_eq!(selected.lines[1], "row 2");
        assert_eq!(selected.matched, None);
        let lines = index.stats().lines;
        assert_eq!(
            opening_target(NonZeroUsize::new(lines), lines),
            Some(lines - 1)
        );
        assert_eq!(opening_target(NonZeroUsize::new(1), 0), None);
        for line in [
            None,
            NonZeroUsize::new(lines + 1),
            NonZeroUsize::new(usize::MAX),
        ] {
            assert_eq!(opening_target(line, lines), None);
            assert_eq!(
                opening_page(&index, line, &cancel)?.first,
                index.last_page()
            );
        }
        Ok(())
    }

    #[test]
    fn picker_reserves_the_export_without_replacing_the_open_log_dialog() -> Result<()> {
        let (mut document, _) = Document::open("/srv/server.log".into(), LogStart::Page(None));
        document.snapshot = Some(log_snapshot(&TransferCancel::default())?);
        document.working = false;
        document.export_status = Some("Saved previous report".into());
        document.view.get_or_init(View::empty);
        let kind = LogSaveKind::Snapshot;
        let captured = document
            .capture_export("test@host:22".into(), kind)
            .unwrap();
        assert!(document.view.get().is_some());
        assert_eq!(
            document.export_status.as_deref(),
            Some("Saved previous report")
        );
        assert!(
            document
                .capture_export("other@host:22".into(), kind)
                .is_none()
        );
        drop(document);
        let mut output = Vec::new();
        captured.write(&mut output)?;
        assert!(output.ends_with(b"ready\n"));
        Ok(())
    }

    #[test]
    fn pausing_and_closing_follow_cancel_the_pending_capture() -> Result<()> {
        let path = "/srv/server.log";
        let (mut document, initial) = Document::open(path.into(), LogStart::Page(None));
        assert!(matches!(
            initial,
            Operation::CaptureLog {
                previous: None,
                output: Some(_),
                ..
            }
        ));
        assert!(document.follow_capture_cancel().is_none());

        let preview_cancel = TransferCancel::default();
        document.snapshot = Some(log_snapshot(&preview_cancel)?);
        document.working = false;
        document.following = true;

        assert!(matches!(
            document.poll(),
            Some(Operation::CaptureLog {
                path: target,
                previous: Some(version),
                output: Some(_),
            }) if target == path && version.bytes == b"ready\n".len() as u64
        ));
        let capture = document.follow_capture_cancel().unwrap().clone();
        assert!(!capture.is_cancelled());

        document.pause_follow();
        assert!(capture.is_cancelled());
        let snapshot = document.snapshot.as_ref().unwrap();
        let read = Read::Page(0)
            .run(
                &snapshot.index,
                document.timestamps,
                &preview_cancel,
                Location::Page(0),
                Travel::Visit,
            )?
            .unwrap();
        assert_eq!(read.page.lines, ["ready"]);

        assert!(matches!(
            document.poll(),
            Some(Operation::CaptureLog {
                previous: Some(_),
                output: None,
                ..
            })
        ));
        assert!(document.follow_capture_cancel().is_none());

        document.following = true;
        assert!(matches!(
            document.poll(),
            Some(Operation::CaptureLog {
                output: Some(_),
                ..
            })
        ));
        let resumed = document.follow_capture_cancel().unwrap().clone();
        assert!(!resumed.is_cancelled());
        drop(document);
        assert!(resumed.is_cancelled());
        assert!(!preview_cancel.is_cancelled());
        Ok(())
    }
}
