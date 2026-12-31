use super::*;
mod popout;
use crate::app::log_navigation::{History, Travel};
use crate::app::log_text::{self, Query, TimestampFormat};
use chrono::{DateTime, Utc};
use navigation::{Location, Movement, PageRequest};
use std::{borrow::Cow, cell::OnceCell, num::NonZeroUsize};
use w11term::sftp::TransferCancel;
use w11term::ssh::health::{LogFollowState, RecentLogSnapshot};

mod assistance;
pub(in crate::app::health) use assistance::SftpReview;
mod bookmark_report;
mod bookmarks;
mod disk;
mod export;
mod interval;
pub(super) use interval::Anchors;
mod live_filter;
mod navigation;
mod occurrences;
pub(in crate::app::health) mod offline;
mod results;

const PAGE_LINES: usize = 32;
#[cfg(test)]
use log_text::DISPLAY_COLUMNS;
const MATCH_CONTEXT: usize = 3;
const FOLLOW_POLL_MS: u32 = 200;

#[derive(Clone)]
pub struct Snapshot {
    lines: Lines,
    first: usize,
    shortened: bool,
    from_follow: bool,
}

#[derive(Clone)]
enum Lines {
    InMemory(Arc<[Arc<str>]>),
    Indexed(Arc<disk::Snapshot>),
}

impl Snapshot {
    fn tail(snapshot: w11term::ssh::health::LogFollowSnapshot) -> Self {
        Self {
            lines: Lines::InMemory(snapshot.lines),
            first: snapshot.first,
            shortened: snapshot.shortened,
            from_follow: true,
        }
    }

    pub(super) fn new(output: &str) -> Self {
        Self {
            lines: Lines::InMemory(if output.trim().is_empty() {
                Arc::default()
            } else {
                triage::display_output(output)
                    .lines()
                    .map(Arc::from)
                    .collect()
            }),
            first: 0,
            shortened: false,
            from_follow: false,
        }
    }

    pub(super) fn from_recent(snapshot: RecentLogSnapshot) -> Self {
        Self {
            first: snapshot.dropped,
            shortened: snapshot.shortened,
            ..Self::new(&snapshot.text)
        }
    }

    #[cfg(test)]
    fn from_file(file: std::fs::File, cancel: &mut oneshot::Receiver<()>) -> anyhow::Result<Self> {
        Ok(Capture::from_file(file, cancel, None)?.snapshot)
    }

    fn len(&self) -> usize {
        match &self.lines {
            Lines::InMemory(lines) => lines.len(),
            Lines::Indexed(snapshot) => snapshot.len,
        }
    }

    fn index(&self) -> Option<&Arc<disk::Snapshot>> {
        match &self.lines {
            Lines::Indexed(snapshot) => Some(snapshot),
            Lines::InMemory(_) => None,
        }
    }
}

/// Resolve the initial position on the capture worker so the viewer can
/// present the right page immediately, without a synthetic navigation step.
pub struct Capture {
    snapshot: Snapshot,
    event: Option<EventPosition>,
}

#[derive(Clone, Copy)]
struct EventPosition {
    at: DateTime<Utc>,
    nearest: Option<usize>,
}

impl Capture {
    pub(super) fn recent(snapshot: Snapshot) -> Self {
        Self {
            snapshot,
            event: None,
        }
    }

    pub(super) fn compose(output: &str, shortened: bool, event: Option<DateTime<Utc>>) -> Self {
        let snapshot = Snapshot {
            shortened,
            ..Snapshot::new(output)
        };
        let event = event.map(|at| {
            let mut nearest =
                w11term::ssh::health::log_snapshot::time_lookup::NearestEntry::new(at);
            nearest.push(output.as_bytes());
            EventPosition {
                at,
                nearest: nearest.finish(),
            }
        });
        Self { snapshot, event }
    }

    pub(super) fn from_file(
        file: std::fs::File,
        cancel: &mut oneshot::Receiver<()>,
        event: Option<DateTime<Utc>>,
    ) -> anyhow::Result<Self> {
        let (index, nearest) = disk::Snapshot::build(file, cancel, event)?;
        let snapshot = Snapshot {
            lines: Lines::Indexed(Arc::new(index)),
            first: 0,
            shortened: false,
            from_follow: false,
        };
        Ok(Self {
            snapshot,
            event: event.map(|at| EventPosition { at, nearest }),
        })
    }

    pub(super) fn install(self, slot: &mut Option<Document>) {
        let log = match slot {
            Some(log) => {
                log.replace(self.snapshot);
                log
            }
            None => slot.insert(Document::new(self.snapshot)),
        };
        log.event = self.event;
        if let Some(line) = self.event.and_then(|event| event.nearest) {
            log.first = line.saturating_sub(MATCH_CONTEXT);
            log.selected_line = Some(line);
        }
    }
}

impl Lines {
    fn find(
        &self,
        query: &Query,
        timestamps: TimestampFormat,
        cancel: &TransferCancel,
    ) -> anyhow::Result<SearchHits> {
        match self {
            Self::InMemory(lines) => find(lines, query, timestamps, cancel)
                .map(|hits| SearchHits::InMemory(Arc::new(hits))),
            Self::Indexed(snapshot) => snapshot
                .find(query, timestamps, cancel)
                .map(|hits| SearchHits::Indexed(Arc::new(hits))),
        }
    }

    fn page_at_time(
        &self,
        time: DateTime<Utc>,
        cancel: &TransferCancel,
    ) -> anyhow::Result<(usize, Option<disk::Page>)> {
        match self {
            Self::InMemory(lines) => {
                let (line, _) = w11term::ssh::health::log_snapshot::time_lookup::find_in_lines(
                    lines.iter().map(AsRef::as_ref),
                    time,
                    cancel,
                )?;
                Ok((line, None))
            }
            Self::Indexed(index) => {
                let (line, page) = index.page_at_time(time, false, cancel)?;
                Ok((line, Some(page)))
            }
        }
    }
}

#[derive(Clone)]
pub enum Action {
    Library(saved_searches::Action),
    PopOut(String),
    StartFollow,
    Save(SaveKind),
    SaveFiltered(Arc<()>),
    SaveBookmarks(BookmarkSaveKind),
    CopyEntry,
    ReviewEntry(log_text::ReviewTarget),
    InspectLine(usize),
    Bookmark(bookmarks::Action),
    PauseFollow(Arc<()>, Option<usize>),
    PauseOnMatch(Arc<()>),
    FilterLive(Arc<()>),
    HideMatches(Arc<()>, bool),
    Filtered(Arc<()>, Option<(usize, Vec<Hit>)>),
    LocalTimestamps(bool),
    Query(String),
    Regex(bool),
    MatchCase(bool),
    WholeWord(bool),
    Find { previous: bool },
    Found(Arc<()>, bool, Result<SearchHits, String>),
    Match(bool),
    StepOccurrence(usize, bool),
    ShowMatchResults,
    CloseMatchResults,
    ExpandGaps(bool),
    MatchResultsPage(bool),
    MatchResultsReady(Arc<()>, Result<results::Page, String>),
    OpenMatchResult(usize),
    LineInput(String),
    GoToLine,
    TimeInput(String),
    GoToTime,
    NearestSample(DateTime<Utc>),
    Page(bool),
    Boundary(bool),
    Back,
    Forward,
    PageReady(Arc<()>, Result<PageRead, String>),
}

#[derive(Clone, Copy)]
pub enum BookmarkSaveKind {
    Excerpts,
    File,
}

#[derive(Clone)]
pub enum PageRead {
    Page(disk::Page),
    Occurrence(occurrences::Position, disk::Page),
    TimeEntry {
        line: usize,
        page: Option<disk::Page>,
    },
}

pub use crate::app::text_export::LogSaveKind as SaveKind;

struct Pending {
    ticket: Arc<()>,
    cancel: TransferCancel,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

struct Matches {
    hits: SearchHits,
    first: Option<results::Cursor>,
    selected: Option<results::Cursor>,
}

pub struct MemoryMatches {
    rows: Vec<Hit>,
    pattern: regex::Regex,
    gaps: Arc<crate::app::log_results::Gaps>,
}

#[derive(Clone)]
pub enum SearchHits {
    InMemory(Arc<MemoryMatches>),
    Indexed(Arc<disk::Matches>),
}

impl SearchHits {
    fn gaps(&self) -> &Arc<crate::app::log_results::Gaps> {
        match self {
            Self::InMemory(hits) => &hits.gaps,
            Self::Indexed(hits) => &hits.gaps,
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::InMemory(hits) => hits.rows.len(),
            Self::Indexed(hits) => hits.lines.len(),
        }
    }

    fn first(&self) -> Option<results::Cursor> {
        let hit = match self {
            Self::InMemory(hits) => hits.rows.first().copied(),
            Self::Indexed(hits) => hits.lines.first().map(Hit::at_line),
        }?;
        Some(results::Cursor {
            index: 0,
            line: hit.line,
            byte: hit.byte,
        })
    }

    fn last(&self) -> Option<results::Cursor> {
        let hit = match self {
            Self::InMemory(hits) => hits.rows.last().copied(),
            Self::Indexed(hits) => hits.lines.last().map(Hit::at_line),
        }?;
        Some(results::Cursor {
            index: self.len() - 1,
            line: hit.line,
            byte: hit.byte,
        })
    }

    fn adjacent(&self, current: results::Cursor, forward: bool) -> Option<results::Cursor> {
        current.adjacent(forward, |index| match self {
            Self::InMemory(hits) => hits.rows.get(index).map(|hit| (hit.line, hit.byte)),
            Self::Indexed(hits) => hits
                .lines
                .adjacent(current.line, forward)
                .map(|line| (line, 0)),
        })
    }
}

pub(super) struct Follow {
    stream: LogFollow,
    // Each follow owns its own channel. Readers only see the last tail
    // accepted by the sidebar, including its precise pause-on-match cutoff.
    readers: tokio::sync::watch::Sender<Option<w11term::ssh::health::LogFollowSnapshot>>,
    query_ticket: Arc<()>,
    received: bool,
    filter: Option<Box<live_filter::Filter>>,
    _timer: Option<crate::ui_timer::RetryTimer>,
}

impl Follow {
    pub(super) fn stream(&self) -> &LogFollow {
        &self.stream
    }

    pub(super) fn stream_mut(&mut self) -> &mut LogFollow {
        &mut self.stream
    }

    pub(super) fn new(stream: LogFollow, ctx: &ComponentContext<TerminalApp>) -> Self {
        let sender = ctx.sender();
        let timer = crate::ui_timer::RetryTimer::with_next_delay(FOLLOW_POLL_MS, move || {
            sender.send(Message::Health(crate::app::health::Action::Poll));
            FOLLOW_POLL_MS
        })
        .ok();
        Self {
            stream,
            readers: tokio::sync::watch::channel(None).0,
            query_ticket: Arc::new(()),
            received: false,
            filter: None,
            _timer: timer,
        }
    }

    pub(super) fn poll(&mut self) -> Option<w11term::ssh::health::LogFollowUpdate> {
        self.stream.poll()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hit {
    line: usize,
    byte: usize,
}

impl Matches {
    fn new(hits: SearchHits) -> Self {
        let first = hits.first();
        Self {
            hits,
            first,
            selected: first,
        }
    }

    fn move_to_adjacent(&mut self, forward: bool) {
        if let Some(current) = self.selected {
            self.selected = self.hits.adjacent(current, forward).or_else(|| {
                if forward {
                    self.first
                } else {
                    self.hits.last()
                }
            });
        }
    }

    fn focus(&self, line: usize, text: &str) -> Option<Hit> {
        let cursor = self.selected?;
        let mut hit = Hit {
            line: cursor.line,
            byte: cursor.byte,
        };
        if hit.line != line {
            return None;
        }
        if let SearchHits::Indexed(hits) = &self.hits {
            hit.byte = hits.pattern.find(text)?.start();
        }
        Some(hit)
    }
}

impl Hit {
    fn at_line(line: usize) -> Self {
        Self { line, byte: 0 }
    }
}

pub(super) struct Document {
    search_id: u64,
    snapshot: Snapshot,
    event: Option<EventPosition>,
    visit: Arc<()>,
    query: Query,
    library: saved_searches::LogLibrary,
    search: Option<Pending>,
    matches: Option<Matches>,
    results: results::List,
    opened_entry: Option<usize>,
    occurrence: Option<occurrences::Position>,
    line_input: String,
    time_input: String,
    selected_line: Option<usize>,
    copy_status: Option<String>,
    error: Option<String>,
    first: usize,
    disk_page: Option<disk::Page>,
    page_request: Option<PageRequest>,
    history: History<Location>,
    page_error: Option<String>,
    page_view: OnceCell<View>,
    timestamps: TimestampFormat,
    follow: Option<Follow>,
    paused_hit: Option<Hit>,
    follow_status: Option<String>,
    follow_sources: Option<Arc<[LogFollowState]>>,
    scroll_to_end: bool,
    end: ElementRef<Grid>,
}

impl Document {
    pub(super) fn new(snapshot: Snapshot) -> Self {
        let disk_page = snapshot.index().map(|snapshot| snapshot.initial.clone());
        let first = disk_page.as_ref().map_or_else(
            || snapshot.len().saturating_sub(PAGE_LINES),
            |page| page.first,
        );
        Self {
            search_id: log_text::next_view_id(),
            snapshot,
            event: None,
            visit: Arc::new(()),
            query: Query::default(),
            library: saved_searches::LogLibrary::default(),
            search: None,
            matches: None,
            results: results::List::default(),
            opened_entry: None,
            occurrence: None,
            line_input: String::new(),
            time_input: String::new(),
            selected_line: None,
            copy_status: None,
            error: None,
            first,
            disk_page,
            page_request: None,
            history: History::default(),
            page_error: None,
            page_view: OnceCell::new(),
            timestamps: TimestampFormat::default(),
            follow: None,
            paused_hit: None,
            follow_status: None,
            follow_sources: None,
            scroll_to_end: false,
            end: ElementRef::new(),
        }
    }

    pub(super) fn replace(&mut self, snapshot: Snapshot) {
        let mut next = Self::new(snapshot);
        next.query = std::mem::take(&mut self.query);
        next.timestamps = self.timestamps;
        *self = next;
    }

    pub(super) fn can_search(&self) -> bool {
        self.snapshot.len() != 0
    }

    pub(super) fn visit(&self) -> Arc<()> {
        self.visit.clone()
    }

    pub(super) fn matches_visit(&self, visit: &Arc<()>) -> bool {
        Arc::ptr_eq(&self.visit, visit)
    }

    pub(super) fn can_follow(&self, visit: &Arc<()>) -> bool {
        self.matches_visit(visit) && self.follow.is_none()
    }

    pub(super) fn active_follow(&self) -> Option<&LogFollow> {
        self.follow.as_ref().map(Follow::stream)
    }

    pub(super) fn reading_snapshot(&self) -> bool {
        self.search.is_some() || self.results.request.is_some() || self.page_request.is_some()
    }

    pub(super) fn prepare_for_sibling(&mut self, range: Option<LogRange>) -> bool {
        // Indexed captures keep their local file handle. Only the UI bindings
        // change, and only once the last page or search worker has finished.
        if self.reading_snapshot()
            || (range.is_none() && self.snapshot.index().is_some())
            || (range.is_some() && self.follow.is_some())
        {
            return false;
        }
        self.visit = Arc::new(());
        self.search_id = log_text::next_view_id();
        self.page_view.take();
        self.end = ElementRef::new();
        if let Some(follow) = &mut self.follow {
            // Keep the original stream, pause rule, and popout subscriptions.
            // A filter completion for the old visit can no longer be accepted.
            follow.query_ticket = Arc::new(());
            if let Some(filter) = &mut follow.filter {
                filter.cancel_pending();
            }
            self.scroll_to_end = true;
        }
        true
    }

    pub(super) fn start_follow(&mut self, stream: LogFollow, ctx: &ComponentContext<TerminalApp>) {
        // The stream replaces the buffer and can reuse its original line numbers.
        self.event = None;
        self.search_id = log_text::next_view_id();
        self.invalidate_search();
        self.history = History::default();
        self.paused_hit = None;
        self.page_request = None;
        self.page_error = None;
        self.selected_line = None;
        self.copy_status = None;
        self.page_view.take();
        self.follow_status = Some("Starting live follow…".into());
        self.follow_sources = None;
        self.follow = Some(Follow::new(stream, ctx));
    }

    pub(super) fn pause_follow(&mut self) -> bool {
        if self.follow.take().is_none() {
            return false;
        }
        self.page_view.take();
        self.scroll_to_end = false;
        self.follow_status = Some("Live follow paused".into());
        true
    }

    fn install_tail(&mut self, snapshot: w11term::ssh::health::LogFollowSnapshot) {
        self.disk_page = None;
        if let Some(follow) = &self.follow {
            follow.readers.send_replace(Some(snapshot.clone()));
        }
        self.snapshot = Snapshot::tail(snapshot);
        if self.live_filter().is_none() {
            self.page_view.take();
        }
    }

    // A successful one-shot pause returns the same one-based line number
    // displayed by the sidebar. A redraw or a manual pause returns nothing.
    pub(super) fn poll_follow(&mut self, ctx: &ComponentContext<TerminalApp>) -> Option<usize> {
        if self.scroll_to_end && self.end.request_bring_into_view() {
            self.scroll_to_end = false;
        }
        let follow = self.follow.as_mut()?;
        let update = follow.poll();
        // Observe a final match even if the remote process exited before
        // the next tick. Dropping Follow retires only its tool channels.
        if let Some((capture, byte)) = follow.stream.take_pause() {
            let line = capture.lines.len() - 1;
            let number = capture.first + line + 1;
            self.follow_status = Some(format!("Paused on match · line {number}"));
            self.install_tail(capture);
            self.follow = None;
            self.first = line.saturating_sub(log_text::LINE_CONTEXT);
            self.selected_line = Some(line);
            self.paused_hit = Some(Hit { line, byte });
            self.scroll_to_end = false;
            return Some(number);
        }
        let Some(update) = update else {
            // A sibling may need to finish a canceled scan even on a quiet log.
            self.scan_live_tail(ctx);
            return None;
        };
        self.follow_sources = update.sources;
        if let Some(snapshot) = update.snapshot
            && !matches!(&self.snapshot.lines, Lines::InMemory(lines) if Arc::ptr_eq(lines, &snapshot.lines))
        {
            follow.received = true;
            self.install_tail(snapshot);
            self.first = self.snapshot.len().saturating_sub(PAGE_LINES);
            self.scroll_to_end = self.live_filter().is_none();
        }
        self.follow_status = Some(match update.state {
            LogFollowState::Starting => "Starting live follow…".into(),
            LogFollowState::Following => "Following live output".into(),
            LogFollowState::Ended => {
                self.pause_follow();
                "Live log ended".into()
            }
            LogFollowState::Failed(error) => {
                self.pause_follow();
                triage::display_output(&error)
            }
        });
        self.scan_live_tail(ctx);
        None
    }

    pub(super) fn follow_sources(&self) -> Option<(&[LogFollowState], bool)> {
        Some((self.follow_sources.as_deref()?, self.follow.is_some()))
    }

    fn invalidate_search(&mut self) {
        self.history.new_search();
        if let Some(follow) = &mut self.follow {
            follow.stream.cancel_pause();
            follow.query_ticket = Arc::new(());
            if follow.filter.take().is_some() {
                self.page_view.take();
                self.scroll_to_end = true;
            }
        }
        if self.paused_hit.take().is_some() {
            self.page_view.take();
        }
        self.search = None;
        self.matches = None;
        self.results = results::List::default();
        self.error = None;
    }

    fn selected(&self) -> Option<Hit> {
        let cursor = self.matches.as_ref()?.selected?;
        Some(Hit {
            line: cursor.line,
            byte: cursor.byte,
        })
    }

    fn reveal_match(&mut self, movement: Movement, ctx: &ComponentContext<TerminalApp>) {
        if let Some(hit) = self.selected() {
            self.selected_line = None;
            self.show_page(hit.line.saturating_sub(MATCH_CONTEXT), movement, ctx);
        }
    }

    fn load_match_results(&mut self, first: results::Cursor, ctx: &ComponentContext<TerminalApp>) {
        let Some(matches) = &self.matches else {
            return;
        };
        let visit = self.visit.clone();
        let ticket = Arc::new(());
        let cancel = TransferCancel::default();
        let rejected = message(super::Action::Document(
            visit.clone(),
            Action::MatchResultsReady(
                ticket.clone(),
                Err("Log search results worker is unavailable".into()),
            ),
        ));
        self.results.error = None;
        self.results.request = Some(Pending {
            ticket: ticket.clone(),
            cancel: cancel.clone(),
        });
        let hits = matches.hits.clone();
        let lines = self.snapshot.lines.clone();
        let timestamps = self.timestamps;
        ctx.spawn_background_with_rejection(
            move |_| {
                let page = results::load(first, &hits, &lines, timestamps, &cancel)
                    .map_err(|error| format!("{error:#}"));
                message(super::Action::Document(
                    visit,
                    Action::MatchResultsReady(ticket, page),
                ))
            },
            rejected,
        );
    }

    fn show_page(&mut self, first: usize, movement: Movement, ctx: &ComponentContext<TerminalApp>) {
        self.page_request = None;
        self.page_error = None;
        if self.first != first
            && let Some(index) = self.snapshot.index().cloned()
        {
            self.request_page(movement, ctx, move |cancel| {
                index.page(first, cancel).map(PageRead::Page)
            });
            return;
        }
        self.first = first;
        self.finish_movement(movement);
    }

    fn request_page(
        &mut self,
        movement: Movement,
        ctx: &ComponentContext<TerminalApp>,
        read: impl FnOnce(&TransferCancel) -> anyhow::Result<PageRead> + Send + 'static,
    ) {
        let visit = self.visit.clone();
        let ticket = Arc::new(());
        let cancel = TransferCancel::default();
        self.page_error = None;
        self.page_request = Some(PageRequest {
            worker: Pending {
                ticket: ticket.clone(),
                cancel: cancel.clone(),
            },
            movement,
        });
        let rejected = message(super::Action::Document(
            visit.clone(),
            Action::PageReady(ticket.clone(), Err("Log page worker is unavailable".into())),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let page = read(&cancel).map_err(|error| format!("{error:#}"));
                message(super::Action::Document(
                    visit,
                    Action::PageReady(ticket, page),
                ))
            },
            rejected,
        );
    }

    fn line(&self, line: usize) -> Option<&str> {
        if let Some(page) = &self.disk_page {
            page.lines
                .get(line.checked_sub(page.first)?)
                .map(String::as_str)
        } else if let Lines::InMemory(lines) = &self.snapshot.lines {
            lines.get(line).map(AsRef::as_ref)
        } else {
            None
        }
    }

    fn highlighted_line(&self) -> Option<usize> {
        self.selected_line
            .or_else(|| self.selected().map(|hit| hit.line))
            .or(self.opened_entry)
    }

    fn copyable_line(&self) -> Option<usize> {
        let line = self.highlighted_line()?;
        (self.page_request.is_none()
            && self.search.is_none()
            && self.follow.is_none()
            && !self.results.visible
            && (self.first..self.first + PAGE_LINES).contains(&line)
            && self.line(line).is_some())
        .then_some(line)
    }

    pub(super) fn selected_timestamp(&self) -> Option<DateTime<Utc>> {
        let line = self.line(self.copyable_line()?)?;
        w11term::ssh::health::log_snapshot::text::leading_timestamp(line.as_bytes())
            .map(|stamp| stamp.to_utc())
    }

    pub(super) fn related_time(&self) -> Option<DateTime<Utc>> {
        // The first journal may have no entry at the requested instant. Keep
        // that instant until the reader chooses a different timestamped row.
        if let Some(event) = self.event
            && event.nearest.is_some()
            && self.selected_line == event.nearest
        {
            return Some(event.at);
        }
        self.selected_timestamp()
            .or_else(|| self.event.map(|event| event.at))
    }

    fn show_line(&mut self, line: usize, ctx: &ComponentContext<TerminalApp>) {
        let movement = self.movement(Travel::Visit);
        if let Some(filter) = self.live_filter() {
            self.paused_hit = filter
                .focus(self.snapshot.first + line)
                .map(|hit| Hit { line, ..hit });
        }
        self.pause_follow();
        self.selected_line = Some(line);
        self.show_page(line.saturating_sub(log_text::LINE_CONTEXT), movement, ctx);
    }

    fn display_entry(&self, line: usize) -> Option<Cow<'_, str>> {
        let text = self.timestamps.for_line(self.line(line)?);
        let focus = self
            .matches
            .as_ref()
            .and_then(|matches| matches.focus(line, &text))
            .or_else(|| self.paused_hit.filter(|hit| hit.line == line));
        Some(display_line(text, focus))
    }

    fn copy_entry(
        &mut self,
        visit: &Arc<()>,
        endpoint: &str,
        source: &str,
        snapshot: Option<log_text::SnapshotRef<'_>>,
    ) {
        if Arc::ptr_eq(&self.visit, visit)
            && let Some(line) = self.copyable_line()
            && let Some(text) = self.display_entry(line)
        {
            self.copy_status = Some(log_text::copy_entry(
                endpoint,
                source,
                snapshot,
                self.snapshot.first + line + 1,
                &text,
            ));
        }
    }

    pub(super) fn update(
        &mut self,
        visit: &Arc<()>,
        action: Action,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        if !self.matches_visit(visit) {
            return;
        }
        if let Action::Library(action) = action {
            let target = visit.clone();
            let selected = self.library.update(action, &self.query, ctx, move |a| {
                message(super::Action::Document(target.clone(), Action::Library(a)))
            });
            if let Some(query) = selected
                && query != self.query
            {
                self.query = query;
                self.invalidate_search();
                // Never stop an ongoing tail just to load a saved pattern.
                if self.follow.is_none() && self.can_search() {
                    self.update(visit, Action::Find { previous: false }, ctx);
                }
            }
            return;
        }
        if let Action::PopOut(name) = action {
            self.open_snapshot(name, ctx);
            return;
        }
        if let Action::PauseFollow(ticket, anchor) = action {
            if self
                .follow
                .as_ref()
                .is_some_and(|follow| Arc::ptr_eq(&ticket, &follow.query_ticket))
            {
                if let Some(number) = anchor {
                    // Use the original row the user saw when they clicked,
                    // even if a newer page was published before dispatch.
                    match log_text::original_line_index(
                        number.checked_add(1),
                        self.snapshot.first,
                        self.snapshot.len(),
                    ) {
                        Ok(line) => self.show_line(line, ctx),
                        Err(_) => {
                            self.error =
                                Some("That line has left the live log. Still following.".into())
                        }
                    }
                } else {
                    self.pause_follow();
                }
            }
            return;
        }
        if let Action::Filtered(ticket, result) = action {
            self.finish_live_filter(ticket, result, ctx);
            return;
        }
        if let Action::FilterLive(ticket) = action {
            self.toggle_live_filter(ticket, ctx);
            return;
        }
        if let Action::HideMatches(ticket, hide) = action {
            if let Some(follow) = &mut self.follow
                && Arc::ptr_eq(&ticket, &follow.query_ticket)
                && let Some(filter) = follow.filter.as_mut()
                && filter.hide_matches != hide
            {
                filter.hide_matches = hide;
                follow.query_ticket = Arc::new(());
                self.page_view.take();
                self.scroll_to_end = filter.visible_count() != 0;
            }
            return;
        }
        if let Action::PauseOnMatch(ticket) = action {
            if let Some(follow) = &mut self.follow
                && Arc::ptr_eq(&ticket, &follow.query_ticket)
            {
                follow.query_ticket = Arc::new(());
                self.error = None;
                if follow.stream.pause_armed() {
                    follow.stream.cancel_pause();
                } else if let Err(error) =
                    follow.stream.pause_on_match(&self.query, self.timestamps)
                {
                    self.error = Some(format!("Invalid log search. {error}"));
                }
            }
            return;
        }
        if !self.can_search()
            && (self.follow.is_none()
                || !matches!(
                    action,
                    Action::Query(_)
                        | Action::Regex(_)
                        | Action::MatchCase(_)
                        | Action::WholeWord(_)
                        | Action::LocalTimestamps(_)
                ))
        {
            return;
        }
        let before = (self.first, self.selected(), self.selected_line);
        let movement = self.movement(Travel::Visit);
        match action {
            Action::LocalTimestamps(windows)
                if windows != (self.timestamps == TimestampFormat::Windows) =>
            {
                self.timestamps = if windows {
                    TimestampFormat::Windows
                } else {
                    TimestampFormat::Server
                };
                self.invalidate_search();
                self.copy_status = None;
                self.page_view.take();
                self.scroll_to_end = self.follow.is_some();
            }
            Action::Query(text) if text != self.query.text => {
                self.query.text = text;
                self.invalidate_search();
            }
            Action::Regex(value) if value != self.query.regex => {
                self.query.regex = value;
                self.invalidate_search();
            }
            Action::MatchCase(value) if value != self.query.match_case => {
                self.query.match_case = value;
                self.invalidate_search();
            }
            Action::WholeWord(value) if value != self.query.whole_word => {
                self.query.whole_word = value;
                self.invalidate_search();
            }
            Action::LineInput(text) if text != self.line_input => {
                self.line_input = text;
                self.page_error = None;
            }
            Action::TimeInput(text) if text != self.time_input => {
                self.time_input = text;
                self.page_error = None;
            }
            Action::Find { previous } if self.search.is_none() && !self.query.text.is_empty() => {
                self.pause_follow();
                let visit = self.visit.clone();
                let ticket = Arc::new(());
                let cancel = TransferCancel::default();
                let rejected = message(super::Action::Document(
                    visit.clone(),
                    Action::Found(
                        ticket.clone(),
                        previous,
                        Err("Log search worker is unavailable".into()),
                    ),
                ));
                self.invalidate_search();
                self.search = Some(Pending {
                    ticket: ticket.clone(),
                    cancel: cancel.clone(),
                });
                let lines = self.snapshot.lines.clone();
                let query = self.query.clone();
                let timestamps = self.timestamps;
                ctx.spawn_background_with_rejection(
                    move |_| {
                        let found = lines
                            .find(&query, timestamps, &cancel)
                            .map_err(|error| format!("{error:#}"));
                        message(super::Action::Document(
                            visit,
                            Action::Found(ticket, previous, found),
                        ))
                    },
                    rejected,
                );
            }
            Action::Found(ticket, previous, result)
                if self
                    .search
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(&pending.ticket, &ticket)) =>
            {
                self.search = None;
                match result {
                    Ok(hits) => {
                        let mut matches = Matches::new(hits);
                        if previous {
                            matches.selected = matches.hits.last();
                        }
                        self.matches = Some(matches);
                        self.reveal_match(movement, ctx);
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            Action::Match(forward) => {
                let Some(matches) = self.matches.as_mut() else {
                    return;
                };
                matches.move_to_adjacent(forward);
                self.results.visible = false;
                self.reveal_match(movement, ctx);
            }
            Action::ShowMatchResults
                if self
                    .matches
                    .as_ref()
                    .is_some_and(|matches| matches.selected.is_some()) =>
            {
                self.results.visible = true;
                if self.results.page.is_none()
                    && self.results.request.is_none()
                    && let Some(first) = self.matches.as_ref().and_then(|matches| matches.first)
                {
                    self.load_match_results(first, ctx);
                }
            }
            Action::CloseMatchResults => self.results.visible = false,
            Action::ExpandGaps(open) if self.results.visible => self.results.gaps_open = open,
            Action::MatchResultsPage(forward)
                if self.results.visible && self.results.request.is_none() =>
            {
                if let Some(first) = self
                    .results
                    .page
                    .as_ref()
                    .and_then(|page| page.adjacent(forward))
                {
                    self.load_match_results(first, ctx);
                }
            }
            Action::MatchResultsReady(ticket, result)
                if self
                    .results
                    .request
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(&pending.ticket, &ticket)) =>
            {
                self.results.request = None;
                match result {
                    Ok(page) => self.results.page = Some(page),
                    Err(error) => self.results.error = Some(error),
                }
            }
            Action::OpenMatchResult(index)
                if self.results.visible && self.results.request.is_none() =>
            {
                if let Some(cursor) = self
                    .results
                    .page
                    .as_ref()
                    .and_then(|page| page.cursor(index))
                    && let Some(matches) = self.matches.as_mut()
                {
                    matches.selected = Some(cursor);
                    self.results.visible = false;
                    self.reveal_match(movement, ctx);
                }
            }
            Action::StepOccurrence(line, forward)
                if self.search.is_none()
                    && self.page_request.is_none()
                    && !self.results.visible =>
            {
                if let Some(position) = self.occurrence.clone()
                    && position.line == line
                    && position.can_step(forward)
                    && let Some(disk) = self.snapshot.index().cloned()
                {
                    self.request_page(movement, ctx, move |cancel| {
                        position.step(&disk, forward, cancel)
                    });
                }
            }
            Action::InspectLine(number)
                if self.search.is_none()
                    && self.page_request.is_none()
                    && self.follow.is_none()
                    && !self.results.visible =>
            {
                if let Ok(line) = log_text::original_line_index(
                    Some(number),
                    self.snapshot.first,
                    self.snapshot.len(),
                ) {
                    self.show_line(line, ctx);
                }
            }
            Action::GoToLine if self.search.is_none() && self.page_request.is_none() => {
                match log_text::line_index(
                    &self.line_input,
                    self.snapshot.first,
                    self.snapshot.len(),
                ) {
                    Ok(line) => self.show_line(line, ctx),
                    Err(error) => self.page_error = Some(error),
                }
            }
            Action::NearestSample(time)
                if self.search.is_none()
                    && self.page_request.is_none()
                    && self.follow.is_none()
                    && !self.results.visible =>
            {
                if let Some(index) = self.snapshot.index().cloned() {
                    self.request_page(movement, ctx, move |cancel| {
                        let (line, page) = index.page_at_time(time, true, cancel)?;
                        Ok(PageRead::TimeEntry {
                            line,
                            page: Some(page),
                        })
                    });
                }
            }
            Action::GoToTime if self.search.is_none() && self.page_request.is_none() => {
                match log_text::parse_time(&self.time_input) {
                    Ok(time) => {
                        self.pause_follow();
                        let lines = self.snapshot.lines.clone();
                        self.request_page(movement, ctx, move |cancel| {
                            let (line, page) = lines.page_at_time(time, cancel)?;
                            Ok(PageRead::TimeEntry { line, page })
                        });
                    }
                    Err(error) => self.page_error = Some(error),
                }
            }
            Action::Back | Action::Forward if self.can_travel() => {
                let travel = if matches!(action, Action::Back) {
                    Travel::Back
                } else {
                    Travel::Forward
                };
                if let Some(location) = self.history.target(travel) {
                    self.show_page(location.first, self.movement(travel), ctx);
                }
            }
            Action::Page(forward) if self.page_request.is_none() => {
                let first = if forward {
                    let next = self.first + PAGE_LINES;
                    if next >= self.snapshot.len() {
                        return;
                    }
                    next
                } else {
                    self.first.saturating_sub(PAGE_LINES)
                };
                self.pause_follow();
                self.selected_line = None;
                self.show_page(first, movement, ctx);
            }
            Action::Boundary(latest) if self.page_request.is_none() => {
                self.pause_follow();
                self.selected_line = None;
                let first = if latest {
                    self.snapshot.len().saturating_sub(PAGE_LINES)
                } else {
                    0
                };
                self.show_page(first, movement, ctx);
            }
            Action::PageReady(ticket, result)
                if self
                    .page_request
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(&pending.worker.ticket, &ticket)) =>
            {
                let movement = self.page_request.take().unwrap().movement;
                match result {
                    Ok(PageRead::Page(page)) => {
                        self.first = page.first;
                        self.disk_page = Some(page);
                    }
                    Ok(PageRead::Occurrence(position, page)) => {
                        self.first = page.first;
                        self.disk_page = Some(page);
                        self.selected_line = Some(position.line);
                        self.occurrence = Some(position);
                    }
                    Ok(PageRead::TimeEntry { line, page }) => {
                        self.first = line.saturating_sub(log_text::LINE_CONTEXT);
                        self.disk_page = page;
                        self.selected_line = Some(line);
                    }
                    Err(error) => {
                        self.restore_location(movement.from);
                        self.page_error = Some(error);
                        return;
                    }
                }
                self.finish_movement(movement);
            }
            _ => {}
        }
        if before != (self.first, self.selected(), self.selected_line) {
            self.page_view.take();
            self.copy_status = None;
        }
    }

    pub(super) fn pause_target(&self) -> Option<(Arc<()>, Option<usize>)> {
        let anchor = self
            .live_filter()
            .and_then(live_filter::Filter::last_visible);
        Some((self.follow.as_ref()?.query_ticket.clone(), anchor))
    }

    pub(super) fn follow_button(&self, available: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let pause = self.pause_target();
        let anchor = pause.as_ref().and_then(|(_, anchor)| *anchor);
        let (name, glyph, action) = if let Some((ticket, _)) = pause {
            (
                "Pause follow",
                "\u{e769}",
                Action::PauseFollow(ticket, anchor),
            )
        } else {
            ("Follow log", "\u{e768}", Action::StartFollow)
        };
        let visit = self.visit.clone();
        title_tools::button(name)
            .grid_column(1)
            .is_enabled(available || self.follow.is_some())
            .on_click(
                ctx.callback(move |_| {
                    message(super::Action::Document(visit.clone(), action.clone()))
                }),
            )
            .content(
                FontIcon::new()
                    .glyph(glyph)
                    .tooltip_with(title_tools::below(match anchor {
                        Some(line) => format!("Pause and show line {} in context", line + 1),
                        None => name.to_owned(),
                    })),
            )
    }

    pub(super) fn view(
        &self,
        name: &str,
        empty: &str,
        save_allowed: bool,
        live_tools: Option<&TerminalApp>,
        times: Option<Anchors>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let dispatch = || {
            let visit = self.visit.clone();
            move |action| message(super::Action::Document(visit.clone(), action))
        };
        let button = |label: &str, enabled, action: Action| {
            let send = dispatch();
            Button::new()
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| send(action.clone())))
                .content(label)
        };
        let page_button = |label: &str, glyph, enabled, action: Action| {
            let send = dispatch();
            title_tools::button(label)
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| send(action.clone())))
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(label)),
                )
        };
        let mut body = Vec::new();
        if self
            .follow
            .as_ref()
            .is_some_and(|follow| follow.stream.pause_armed())
        {
            body.push(KeyedView::new(
                "log-follow-status",
                caption("Following until the next match"),
            ));
        } else if let Some(status) = &self.follow_status {
            body.push(KeyedView::new("log-follow-status", caption(status)));
        }
        if self.snapshot.first != 0 {
            let retained = if self.snapshot.from_follow {
                "Older lines dropped from the live buffer".into()
            } else if self.snapshot.first == 1 {
                "1 earlier log line omitted from this snapshot".into()
            } else {
                format!(
                    "{} earlier log lines omitted from this snapshot",
                    self.snapshot.first
                )
            };
            body.push(KeyedView::new("log-retention", caption(&retained)));
        }
        if self.snapshot.shortened {
            let shortened = if self.snapshot.from_follow {
                "Long live log lines are shortened"
            } else {
                "Some log lines were omitted or shortened"
            };
            body.push(KeyedView::new("log-shortened", caption(shortened)));
        }
        if !self.can_search() && self.follow.is_none() {
            body.push(KeyedView::new("log-empty", caption(empty)));
            return body;
        }
        if self.snapshot.len() > 0 {
            body.push(KeyedView::new(
                "pop-out",
                button(
                    "Pop out log snapshot",
                    true,
                    Action::PopOut(name.to_owned()),
                ),
            ));
        }
        if let Some(index) = self.snapshot.index()
            && index.long_lines > 0
        {
            body.push(KeyedView::new(
                "log-long-lines",
                caption(&format!(
                    "Search skips {} lines over 64 KiB",
                    index.long_lines
                )),
            ));
        }
        let edit_query = dispatch();
        let edit_regex = dispatch();
        let edit_case = dispatch();
        let edit_word = dispatch();
        let edit_timestamp_format = dispatch();
        let search_name = format!("Find in {}", name.to_lowercase());
        let mut search = vec![KeyedView::new(
            "query",
            TextBox::new()
                .automation_name(&search_name)
                .min_width(0.0)
                .automation_id(crate::input::HEALTH_LOG_QUERY_TAG)
                .placeholder_text(search_name)
                .text(&self.query.text)
                .on_text_changed(ctx.callback(move |text| edit_query(Action::Query(text)))),
        )];
        if let Some(follow) = &self.follow {
            let armed = follow.stream.pause_armed();
            let (label, glyph) = if armed {
                ("Cancel pause on match", "\u{e711}")
            } else {
                ("Pause on next match", "\u{e769}")
            };
            let ticket = follow.query_ticket.clone();
            let send = dispatch();
            search.push(KeyedView::new(
                "pause",
                title_tools::button(label)
                    .grid_column(1)
                    .is_enabled(armed || !self.query.text.is_empty())
                    .on_click(ctx.callback(move |_| send(Action::PauseOnMatch(ticket.clone()))))
                    .content(
                        FontIcon::new()
                            .glyph(glyph)
                            .tooltip_with(title_tools::below(label)),
                    ),
            ));
            let (label, glyph) = if follow.filter.is_some() {
                ("Show all live lines", "\u{e894}")
            } else {
                ("Show only matching live lines", "\u{e71c}")
            };
            let ticket = follow.query_ticket.clone();
            let send = dispatch();
            search.push(KeyedView::new(
                "filter",
                title_tools::button(label)
                    .grid_column(2)
                    .is_enabled(!self.query.text.is_empty())
                    .on_click(ctx.callback(move |_| send(Action::FilterLive(ticket.clone()))))
                    .content(
                        FontIcon::new()
                            .glyph(glyph)
                            .tooltip_with(title_tools::below(label)),
                    ),
            ));
        }
        let find = dispatch();
        let library = dispatch();
        search.push(KeyedView::new(
            "star",
            self.library
                .button(4, ctx, move |a| library(Action::Library(a)))
                .tooltip_with(title_tools::below("Saved searches")),
        ));
        search.push(KeyedView::new(
            "find",
            title_tools::button("Find")
                .grid_column(3)
                .is_enabled(
                    self.can_search() && self.search.is_none() && !self.query.text.is_empty(),
                )
                .on_click(ctx.callback(move |_| find(Action::Find { previous: false })))
                .content(
                    FontIcon::new()
                        .glyph("\u{e721}")
                        .tooltip_with(title_tools::below("Find · Enter")),
                ),
        ));
        let last = (self.first + PAGE_LINES).min(self.snapshot.len());
        body.extend([
            KeyedView::new(
                "log-timestamps",
                CheckBox::new()
                    .automation_name("Windows local timestamps")
                    .is_checked(self.timestamps == TimestampFormat::Windows)
                    .on_is_checked_changed(ctx.callback(move |windows| {
                        edit_timestamp_format(Action::LocalTimestamps(windows))
                    }))
                    .content("Windows local timestamps"),
            ),
            KeyedView::new(
                "log-search",
                Grid::new()
                    .columns([
                        GridLength::STAR,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                    ])
                    .column_spacing(4.0)
                    .keyed_children(search),
            ),
            KeyedView::new(
                "log-search-options",
                StackPanel::new()
                    .spacing(6.0)
                    .orientation(Orientation::Horizontal)
                    .children((
                        CheckBox::new()
                            .min_width(0.0)
                            .is_checked(self.query.regex)
                            .on_is_checked_changed(
                                ctx.callback(move |v| edit_regex(Action::Regex(v))),
                            )
                            .content("Regex"),
                        CheckBox::new()
                            .min_width(0.0)
                            .is_checked(self.query.match_case)
                            .on_is_checked_changed(
                                ctx.callback(move |v| edit_case(Action::MatchCase(v))),
                            )
                            .content("Match case"),
                        CheckBox::new()
                            .min_width(0.0)
                            .is_checked(self.query.whole_word)
                            .on_is_checked_changed(
                                ctx.callback(move |v| edit_word(Action::WholeWord(v))),
                            )
                            .content("Whole word"),
                    )),
            ),
        ]);
        let target = self.visit.clone();
        if let Some(panel) = self.library.panel(&self.query, ctx, move |a| {
            message(super::Action::Document(target.clone(), Action::Library(a)))
        }) {
            body.push(KeyedView::new("saved-searches", panel));
        }
        if let Some(matches) = &self.matches
            && let Some(selected) = matches.selected
        {
            if self.results.visible {
                body.push(KeyedView::new(
                    "log-match-results",
                    results::view(self, matches.hits.len(), save_allowed, ctx),
                ));
                return body;
            }
            body.push(KeyedView::new(
                "log-match",
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(6.0)
                    .children((
                        caption(&format!(
                            "Match {} of {} · line {}",
                            selected.index + 1,
                            matches.hits.len(),
                            self.snapshot.first + selected.line + 1
                        )),
                        self.save_button(SaveKind::Matches, save_allowed, ctx),
                    )),
            ));
            body.push(KeyedView::new(
                "log-match-actions",
                StackPanel::new()
                    .spacing(6.0)
                    .orientation(Orientation::Horizontal)
                    .children((
                        page_button(
                            "Previous match",
                            "\u{e76b}",
                            selected.index > 0,
                            Action::Match(false),
                        ),
                        page_button(
                            "Next match",
                            "\u{e76c}",
                            selected.index + 1 < matches.hits.len(),
                            Action::Match(true),
                        ),
                        button(
                            if self.results.page.is_some() {
                                "Back to matches"
                            } else {
                                "Show matches"
                            },
                            self.page_request.is_none(),
                            Action::ShowMatchResults,
                        ),
                    )),
            ));
        } else if let Some(error) = &self.error {
            body.push(KeyedView::new("log-search-status", caption(error)));
        } else if self.search.is_some() {
            body.push(KeyedView::new(
                "log-search-status",
                caption("Searching snapshot…"),
            ));
        } else if self
            .matches
            .as_ref()
            .is_some_and(|matches| matches.hits.len() == 0)
        {
            body.push(KeyedView::new(
                "log-search-status",
                caption("No matching lines in this snapshot"),
            ));
        }
        if let Some(follow) = &self.follow
            && let Some(filter) = &follow.filter
        {
            let ticket = follow.query_ticket.clone();
            let send = dispatch();
            let export = dispatch();
            let save_ticket = ticket.clone();
            let save_label = "Save filtered lines…";
            body.push(KeyedView::new(
                "log-filter-count",
                Grid::new()
                    .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        CheckBox::new()
                            .automation_name("Hide matches")
                            .min_width(0.0)
                            .is_checked(filter.hide_matches)
                            .on_is_checked_changed(ctx.callback(move |hide| {
                                send(Action::HideMatches(ticket.clone(), hide))
                            }))
                            .content("Hide matches"),
                        caption(&filter.status())
                            .grid_column(1)
                            .vertical_alignment(VerticalAlignment::Center),
                        title_tools::button(save_label)
                            .grid_column(2)
                            .width(32.0)
                            .height(32.0)
                            .is_enabled(save_allowed && filter.visible_count() != 0)
                            .on_click(ctx.callback(move |_| {
                                export(Action::SaveFiltered(save_ticket.clone()))
                            }))
                            .content(
                                FontIcon::new()
                                    .glyph("\u{e74e}")
                                    .tooltip_with(title_tools::below(save_label)),
                            ),
                    )),
            ));
            if !follow.received {
                return body;
            }
        }
        if !self.can_search() {
            body.push(KeyedView::new("log-empty", caption(empty)));
            return body;
        }
        if let Some(position) = &self.occurrence {
            let idle = self.search.is_none() && self.page_request.is_none();
            let step = |label, glyph, forward| {
                page_button(
                    label,
                    glyph,
                    idle && position.can_step(forward),
                    Action::StepOccurrence(position.line, forward),
                )
            };
            body.push(KeyedView::new(
                "compared-message",
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(4.0)
                    .children((
                        caption(&format!(
                            "Occurrence {} of {} · line {}",
                            position.ordinal,
                            position.total,
                            self.snapshot.first + position.line + 1
                        ))
                        .vertical_alignment(VerticalAlignment::Center),
                        StackPanel::new()
                            .grid_column(1)
                            .orientation(Orientation::Horizontal)
                            .children((
                                step("Previous occurrence of compared message", "\u{e76b}", false),
                                step("Next occurrence of compared message", "\u{e76c}", true),
                            )),
                    )),
            ));
        }
        let edit_line = dispatch();
        let jump = dispatch();
        let range = if self.live_filter().is_some() {
            format!(
                "Retained lines {}–{}",
                self.snapshot.first + 1,
                self.snapshot.first + self.snapshot.len()
            )
        } else {
            format!(
                "Lines {}–{} of {}",
                self.snapshot.first + self.first + 1,
                self.snapshot.first + last,
                self.snapshot.first + self.snapshot.len()
            )
        };
        body.push(KeyedView::new(
            "log-range",
            log_text::line_navigation(
                &range,
                "ssh-log-range",
                crate::input::HEALTH_LOG_LINE_TAG,
                &self.line_input,
                self.search.is_none() && self.page_request.is_none(),
                ctx.callback(move |text| edit_line(Action::LineInput(text))),
                ctx.callback(move |_| jump(Action::GoToLine)),
            ),
        ));
        if let Some(filter) = self.live_filter() {
            if let Some(error) = &self.page_error {
                body.push(KeyedView::new("log-page-status", caption(error)));
            }
            if filter.visible_count() != 0 {
                body.push(self.log_page(name, last));
            }
            return body;
        }
        let edit_time = dispatch();
        let jump_time = dispatch();
        let times = times.filter(|_| self.snapshot.index().is_some() && self.follow.is_none());
        let navigation = log_text::time_navigation(
            crate::input::HEALTH_LOG_TIME_TAG,
            &self.time_input,
            self.search.is_none() && self.page_request.is_none(),
            ctx.callback(move |text| edit_time(Action::TimeInput(text))),
            ctx.callback(move |_| jump_time(Action::GoToTime)),
        );
        let navigation = match times {
            Some(times) => self.with_anchors(navigation, times, ctx),
            None => navigation,
        };
        body.push(KeyedView::new("log-time", navigation));
        if let Some(status) = self
            .page_error
            .as_deref()
            .or(self.page_request.as_ref().map(|_| "Reading log page…"))
        {
            body.push(KeyedView::new("log-page-status", caption(status)));
        } else if let Some(line) = self.selected_line {
            body.push(KeyedView::new(
                "log-page-status",
                caption(&format!("Showing line {}", self.snapshot.first + line + 1)),
            ));
            if let Some(offset) = times
                .and_then(|times| self.anchor_offset(line, times))
                .or_else(|| self.event_offset(line))
            {
                body.push(KeyedView::new("log-sample-offset", caption(&offset)));
            }
        }
        if let Some(line) = self.copyable_line() {
            let mut row = vec![KeyedView::new(
                "copy",
                button("Copy log entry", true, Action::CopyEntry),
            )];
            row.push(KeyedView::new(
                "explain",
                page_button(
                    log_text::REVIEW_ENTRY,
                    "\u{e897}",
                    true,
                    Action::ReviewEntry(self.review_target(line)),
                ),
            ));
            if let Some(app) = live_tools
                && let Some(line) = NonZeroUsize::new(self.snapshot.first + line + 1)
            {
                row.extend(app.health_log_attachment_button(ctx));
                row.push(KeyedView::new(
                    "bookmark",
                    page_button(
                        "Bookmark highlighted live line…",
                        "\u{e728}",
                        save_allowed,
                        Action::Save(SaveKind::BookmarkedSnapshot(line)),
                    ),
                ));
            }
            if let Some(status) = &self.copy_status {
                row.push(KeyedView::new("status", caption(status)));
            }
            body.push(KeyedView::new(
                "log-copy",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .keyed_children(row),
            ));
        }
        body.push(self.log_page(name, last));
        let mut controls = Vec::new();
        if self.history.can_back() || self.history.can_forward() {
            let idle = self.can_travel();
            controls.extend([
                KeyedView::new(
                    "back",
                    page_button(
                        "Back in log",
                        "\u{e72b}",
                        idle && self.history.can_back(),
                        Action::Back,
                    ),
                ),
                KeyedView::new(
                    "forward",
                    page_button(
                        "Forward in log",
                        "\u{e72a}",
                        idle && self.history.can_forward(),
                        Action::Forward,
                    ),
                ),
            ]);
        }
        if self.snapshot.len() > PAGE_LINES {
            let earlier = self.page_request.is_none() && self.first > 0;
            let later = self.page_request.is_none() && last < self.snapshot.len();
            controls.extend([
                KeyedView::new(
                    "first",
                    page_button(
                        "First log page",
                        "\u{e892}",
                        earlier,
                        Action::Boundary(false),
                    ),
                ),
                KeyedView::new(
                    "earlier",
                    page_button("Earlier lines", "\u{e76b}", earlier, Action::Page(false)),
                ),
                KeyedView::new(
                    "later",
                    page_button("Later lines", "\u{e76c}", later, Action::Page(true)),
                ),
                KeyedView::new(
                    "last",
                    page_button("Last log page", "\u{e893}", later, Action::Boundary(true)),
                ),
            ]);
        }
        if !controls.is_empty() {
            body.push(KeyedView::new(
                "log-pages",
                StackPanel::new()
                    .spacing(6.0)
                    .orientation(Orientation::Horizontal)
                    .keyed_children(controls),
            ));
        }
        body
    }

    fn log_page(&self, name: &str, last: usize) -> KeyedView {
        let highlighted = self.highlighted_line();
        let key = if self.live_filter().is_some() {
            "log-filtered".to_owned()
        } else {
            format!("log-{}-{highlighted:?}", self.first)
        };
        KeyedView::new(
            key,
            self.page_view
                .get_or_init(|| {
                    let text = if let Some(filter) = self.live_filter() {
                        log_text::numbered_view(name, "ssh-inventory-log", filter.rows(self), None)
                    } else {
                        log_text::view(
                            name,
                            "ssh-inventory-log",
                            self.snapshot.first + self.first,
                            (self.first..last).filter_map(|line| self.display_entry(line)),
                            highlighted.map(|line| self.snapshot.first + line),
                        )
                    };
                    ScrollViewer::new()
                        .max_height(320.0)
                        .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
                        .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                        .content(
                            StackPanel::new().children((
                                text,
                                Grid::new()
                                    .element_ref(&self.end)
                                    .height(1.0)
                                    .width(1.0)
                                    .horizontal_alignment(HorizontalAlignment::Left),
                            )),
                        )
                })
                .clone(),
        )
    }
}

impl crate::app::health::Panel {
    fn visible_log(&self) -> Option<&Document> {
        if !self.open || self.trace_draft.is_some() {
            return None;
        }
        let document = match (&self.saved, &self.sftp_review) {
            (Some(saved::ViewState::Log(state)), _) => state.document()?,
            (Some(_), _) => return None,
            (None, Some(source)) => &source.document,
            (None, None) => self.inventory.as_ref()?.log.as_ref()?,
        };
        Some(document)
    }

    fn searchable_log(&self) -> Option<&Document> {
        self.visible_log().filter(|log| log.can_search())
    }

    pub(in crate::app) fn log_buttons(&self) -> Option<crate::input::NavigationButtons> {
        self.visible_log().map(Document::navigation_buttons)
    }

    pub(in crate::app::health) fn log_search_id(&self) -> Option<u64> {
        self.searchable_log().map(|document| document.search_id)
    }
}

impl TerminalApp {
    pub(in crate::app) fn submit_health_log(
        &mut self,
        id: u64,
        navigation: crate::input::LogNavigation,
        ctx: &ComponentContext<Self>,
    ) {
        use crate::input::LogNavigation;
        if matches!(navigation, LogNavigation::Back | LogNavigation::Forward)
            && (self.active_drawer() != Some(ActiveDrawer::Health)
                || self.picker.is_some()
                || self.switcher.is_some()
                || !self.can_open_window_dialog())
        {
            return;
        }
        let Some(document) = self
            .health
            .searchable_log()
            .filter(|log| log.search_id == id)
        else {
            return;
        };
        let action = match navigation {
            LogNavigation::Back => Action::Back,
            LogNavigation::Forward => Action::Forward,
            LogNavigation::Find { previous } if document.selected().is_some() => {
                Action::Match(!previous)
            }
            LogNavigation::Find { previous } => Action::Find { previous },
            LogNavigation::Line if !document.line_input.trim().is_empty() => Action::GoToLine,
            LogNavigation::Time if !document.time_input.trim().is_empty() => Action::GoToTime,
            _ => return,
        };
        self.health_inventory_action(super::Action::Document(document.visit(), action), ctx);
    }
}

fn display_line(line: Cow<'_, str>, focus: Option<Hit>) -> Cow<'_, str> {
    log_text::preview(line, focus.map(|hit| hit.byte))
}

fn find(
    lines: &[Arc<str>],
    query: &Query,
    timestamps: TimestampFormat,
    cancel: &TransferCancel,
) -> anyhow::Result<MemoryMatches> {
    let pattern = query.compile().context("Invalid log search")?;
    let rows = scan(lines, 0, &pattern, timestamps, cancel);
    let mut tracker = crate::app::log_results::Gaps::tracker();
    for hit in &rows {
        anyhow::ensure!(!cancel.is_cancelled(), "Log search cancelled");
        tracker.record(hit.line + 1, lines[hit.line].as_bytes());
    }
    anyhow::ensure!(!cancel.is_cancelled(), "Log search cancelled");
    let gaps = crate::app::log_results::Gaps::finish(tracker, |index| rows[index].byte);
    Ok(MemoryMatches {
        rows,
        pattern,
        gaps,
    })
}

fn scan(
    lines: &[Arc<str>],
    first: usize,
    pattern: &regex::Regex,
    timestamps: TimestampFormat,
    cancel: &TransferCancel,
) -> Vec<Hit> {
    let mut matches = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if cancel.is_cancelled() {
            break;
        }
        if let Some(hit) = pattern.find(&timestamps.for_line(line)) {
            matches.push(Hit {
                line: first + index,
                byte: hit.start(),
            });
        }
    }
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn related_journals_keep_the_requested_time_until_another_line_is_chosen() {
        let at = "2026-11-01T09:00:00Z".parse().unwrap();
        let rows = "2026-11-01T08:59:59Z before\n2026-11-01T09:00:00.120Z after";
        let mut slot = None;
        Capture::compose(rows, false, Some(at)).install(&mut slot);
        let log = slot.as_mut().unwrap();
        assert_eq!(log.event_offset(1).as_deref(), Some("120 ms after event"));
        assert_eq!(log.related_time(), Some(at));
        log.selected_line = Some(0);
        assert_eq!(log.related_time(), Some(at - chrono::Duration::seconds(1)));
        assert_eq!(log.event_offset(0).as_deref(), Some("1 s before event"));
        Capture::compose("no timestamp", false, Some(at)).install(&mut slot);
        assert_eq!(slot.as_ref().unwrap().related_time(), Some(at));
        Capture::compose(rows, false, None).install(&mut slot);
        let log = slot.as_mut().unwrap();
        assert_eq!(log.related_time(), None);
        log.selected_line = Some(0);
        assert_eq!(log.related_time(), Some(at - chrono::Duration::seconds(1)));
        assert_eq!(log.event_offset(0), None);
    }

    #[test]
    fn event_ranges_open_at_the_closest_line_on_disk_and_in_compose_logs() -> anyhow::Result<()> {
        use std::io::Write;
        let event = "2026-11-01T09:00:00.800Z".parse().unwrap();
        let rows = format!(
            "{}2026-11-01T09:00:00.100Z first\n2026-11-01T09:00:00.810Z closest\n{}",
            "before\n".repeat(80),
            "2026-11-01T09:00:01Z after\n".repeat(100)
        );
        let mut file = tempfile::tempfile()?;
        file.write_all(rows.as_bytes())?;
        let (_tx, mut cancel) = oneshot::channel();
        let mut slot = None;
        for capture in [
            Capture::from_file(file, &mut cancel, Some(event))?,
            Capture::compose(&rows, false, Some(event)),
        ] {
            capture.install(&mut slot);
            let log = slot.as_ref().unwrap();
            assert_eq!(log.first, 81 - MATCH_CONTEXT);
            assert_eq!(log.copyable_line(), Some(81));
            assert!(log.line(81).unwrap().ends_with("closest"));
            assert!(!log.history.can_back());
        }
        for capture in [
            Capture::compose(&rows, false, None),
            Capture::compose(&"no timestamp\n".repeat(80), false, Some(event)),
        ] {
            capture.install(&mut slot);
            let log = slot.as_ref().unwrap();
            assert_eq!(log.first, log.snapshot.len() - PAGE_LINES);
            assert_eq!(log.selected_line, None);
        }
        Ok(())
    }

    #[test]
    fn range_anchor_uses_only_a_visible_highlight_with_a_leading_timestamp() {
        let mut log = Document::new(Snapshot::new(
            "2026-11-01T01:30:00.123456-07:00 first\nsecond at 2026-11-01T01:30:00-08:00",
        ));
        assert_eq!(log.selected_timestamp(), None);
        log.selected_line = Some(1);
        assert_eq!(log.selected_timestamp(), None);
        log.selected_line = Some(0);
        let expected = "2026-11-01T08:30:00.123456Z".parse().unwrap();
        for format in [TimestampFormat::Windows, TimestampFormat::Server] {
            log.timestamps = format;
            assert_eq!(log.selected_timestamp(), Some(expected));
        }
        log.results.visible = true;
        assert_eq!(log.selected_timestamp(), None);
        log.results.visible = false;
        log.first = 1;
        assert_eq!(log.selected_timestamp(), None);
    }

    #[test]
    fn keyboard_match_navigation_wraps_in_both_directions() {
        let snapshot = Snapshot::new("a\nb\nc\n-x\nd\ne\nf\ng\nh\ni\nj\n-------x");
        let query = Query {
            text: "x".into(),
            ..Default::default()
        };
        let mut matches = Matches::new(
            snapshot
                .lines
                .find(&query, TimestampFormat::Server, &TransferCancel::default())
                .unwrap(),
        );
        assert_eq!(matches.selected.unwrap().line, 3);
        matches.move_to_adjacent(false);
        assert_eq!(matches.selected.unwrap().line, 11);
        assert_eq!(matches.selected.unwrap().byte, 7);
        matches.move_to_adjacent(true);
        assert_eq!(matches.selected.unwrap().line, 3);
        matches.move_to_adjacent(true);
        assert_eq!(matches.selected.unwrap().line, 11);
    }

    #[test]
    fn recent_log_uses_the_original_line_numbers_after_omitting_a_prefix() {
        let snapshot = Snapshot::from_recent(RecentLogSnapshot {
            text: "retained first\nretained second\n".into(),
            dropped: 17,
            shortened: true,
        });
        assert_eq!(snapshot.len(), 2);
        assert!(snapshot.shortened);
        assert!(!snapshot.from_follow);
        assert_eq!(
            log_text::line_index("18", snapshot.first, snapshot.len()).unwrap(),
            0
        );
        assert!(log_text::line_index("17", snapshot.first, snapshot.len()).is_err());
    }

    #[test]
    fn matches_lines_across_the_capture_and_respects_search_options() {
        let snapshot = Snapshot::new("Worker [ready]\r\nworker ready\nWORKER [READY]\n");
        let mut query = Query {
            text: "[ready]".into(),
            ..Query::default()
        };
        let cancel = TransferCancel::default();
        let matching_lines = |query: &Query| {
            let SearchHits::InMemory(hits) = snapshot
                .lines
                .find(query, TimestampFormat::Windows, &cancel)
                .unwrap()
            else {
                panic!("expected a short in-memory log");
            };
            hits.rows.iter().map(|hit| hit.line).collect::<Vec<_>>()
        };
        assert_eq!(matching_lines(&query), [0, 2]);
        query.match_case = true;
        assert_eq!(matching_lines(&query), [0]);
        query.text = "worker ready$".into();
        query.regex = true;
        assert_eq!(matching_lines(&query), [1]);
        query.text = "[".into();
        assert!(
            snapshot
                .lines
                .find(&query, TimestampFormat::Windows, &cancel)
                .is_err()
        );
    }

    #[test]
    fn searches_the_selected_timestamp_representation() {
        let original = "2026-01-01T00:05:00.001020300Z";
        let line = Arc::from(format!("{original} ready"));
        let lines = [line];
        let query = Query {
            text: original.into(),
            ..Default::default()
        };
        let cancel = TransferCancel::default();
        assert_eq!(
            find(&lines, &query, TimestampFormat::Server, &cancel)
                .unwrap()
                .rows
                .len(),
            1
        );
        assert!(
            find(&lines, &query, TimestampFormat::Windows, &cancel)
                .unwrap()
                .rows
                .is_empty()
        );
    }

    #[test]
    fn long_unicode_lines_show_context_around_matches_beyond_the_preview() {
        let prefix = "雪".repeat(DISPLAY_COLUMNS * 2);
        let text = format!("{prefix} ERROR finished");
        let preview = display_line(
            text.as_str().into(),
            Some(Hit {
                line: 0,
                byte: prefix.len() + 1,
            }),
        );
        assert!(preview.starts_with("…雪") && preview.ends_with(" ERROR finished"));
        assert!(preview.chars().count() < DISPLAY_COLUMNS);
    }
}
