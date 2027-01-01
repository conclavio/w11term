//! Detached Health log reader. Follow an existing sidebar feed on request
//! without retaining a terminal, SSH connection or cancellation handle.
use super::*;
use crate::app::openrouter_assistance::reader as review;
use filtered::Filtered;
use history::Location;

mod copy;
mod entry;
mod filtered;
mod gaps;
mod history;
mod keys;
mod live;
mod sftp;
#[cfg(test)]
mod tests;
mod timing;
mod view;

const PAGE: usize = PAGE_LINES;
type Rows = Vec<Row>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    line: usize,
    time: Option<timing::Stamp>,
    text: String,
    highlight: Option<std::ops::Range<usize>>,
}

impl Row {
    fn new(
        line: usize,
        text: std::borrow::Cow<'_, str>,
        hit: Option<std::ops::Range<usize>>,
    ) -> Self {
        let time = timing::stamp(&text);
        let (text, highlight) = match hit {
            Some(hit) => log_text::preview_match(text, hit),
            None => (log_text::preview(text, None).into_owned(), None),
        };
        Self {
            line,
            time,
            text,
            highlight,
        }
    }
}

#[derive(Clone)]
struct Input {
    opening: Arc<Opening>,
    feed: Option<live::Feed>,
    sftp_query: Option<Query>,
}

#[derive(Clone)]
struct Launch {
    input: Input,
    owner: LocalSender<Message>,
}

impl PartialEq for Launch {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.input.opening, &other.input.opening)
    }
}

impl Input {
    fn pane_text(label: &str, text: &str) -> Option<Self> {
        Self::captured_text(format!("Pane text · {label}"), text)
    }

    fn command_output(pane: u64, command: &wezterm_term::CompletedCommand) -> Option<Self> {
        // Window titles can appear outside the app. Keep the raw command line out of them.
        let mut title = format!("Command output · Pane {pane} · Command {}", command.id);
        if let Some(code) = command.exit_code {
            title.push_str(&format!(" · Exit {code}"));
        }
        Self::captured_text(title, command.output.as_deref().ok()?)
    }

    fn captured_text(title: String, text: &str) -> Option<Self> {
        let snapshot = Snapshot::new(text);
        if snapshot.len() == 0 {
            return None;
        }
        let mut document = Document::new(snapshot);
        // Preserve the pane's displayed timestamps, including any original offsets.
        document.timestamps = TimestampFormat::Server;
        document.first = 0;
        Some(Self {
            opening: document.popout_source(title)?,
            feed: None,
            sftp_query: None,
        })
    }

    fn open(self, ctx: &ComponentContext<TerminalApp>) -> bool {
        ctx.open_window(View::component::<Reader>(Launch {
            input: self,
            owner: ctx.sender(),
        }))
    }
}

impl TerminalApp {
    pub(in crate::app) fn open_command_reader(
        pane: u64,
        command: &wezterm_term::CompletedCommand,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        Input::command_output(pane, command).is_some_and(|input| input.open(ctx))
    }

    pub(in crate::app) fn open_pane_reader(
        label: &str,
        text: &str,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        Input::pane_text(label, text).is_some_and(|input| input.open(ctx))
    }
}

#[cfg(test)]
#[test]
fn history_reader_only_retains_output_and_rejects_unavailable_captures() {
    let mut entry = wezterm_term::CompletedCommand {
        id: 14,
        start_token: None,
        finished_at: std::time::Instant::now(),
        timing: Default::default(),
        command: Some("private command arguments".into()),
        reported_directory: Some(Arc::from("/private")),
        exit_code: Some(42),
        output: Ok("before\r\nmatch\r\nafter\r\n".into()),
    };
    let input = Input::command_output(3, &entry).unwrap();
    entry.output = Err("expired");
    assert!(Input::command_output(3, &entry).is_none());
    entry.output = Ok(String::new());
    assert!(Input::command_output(3, &entry).is_none());
    assert_eq!(
        input.opening.source.title,
        "Command output · Pane 3 · Command 14 · Exit 42"
    );
    assert_eq!(
        input
            .opening
            .page
            .rows
            .iter()
            .map(|row| row.text.as_str())
            .collect::<Vec<_>>(),
        ["before", "match", "after"]
    );
}

#[cfg(test)]
#[test]
fn pane_reader_starts_at_the_first_line_with_original_timestamps_and_no_feed() {
    let timestamp = "2026-07-01T00:01:00Z start";
    let text = format!("{timestamp}\n{}last", "row\n".repeat(PAGE));
    let input = Input::pane_text("Pane 8 · build", &text).unwrap();
    assert!(input.feed.is_none() && input.sftp_query.is_none());
    assert_eq!(input.opening.source.title, "Pane text · Pane 8 · build");
    assert_eq!(input.opening.page.rows[0].text, timestamp);
    assert_eq!(input.opening.source.snapshot.len(), PAGE + 2);
    assert!(Input::pane_text("empty", " \n").is_none());
}

#[derive(Clone)]
struct Source {
    title: String,
    snapshot: Snapshot,
    timestamps: TimestampFormat,
}

struct Opening {
    source: Source,
    position: usize,
    focus: Option<usize>,
    page: Page,
}

fn displayed(
    first: usize,
    lines: impl Iterator<Item = impl AsRef<str>>,
    timestamps: TimestampFormat,
    selected: Option<(usize, &Filtered)>,
) -> Rows {
    (first..)
        .zip(lines.take(PAGE))
        .map(|(i, line)| {
            let text = timestamps.for_line(line.as_ref());
            let hit = selected
                .filter(|(row, _)| *row == i)
                .and_then(|(_, filter)| filter.match_range(&text));
            Row::new(i, text, hit)
        })
        .collect()
}

impl Document {
    pub(super) fn open_snapshot(&self, title: String, ctx: &ComponentContext<TerminalApp>) {
        let Some(source) = self.popout_source(title) else {
            return;
        };
        let feed = self
            .follow
            .as_ref()
            .map(|follow| follow.readers.subscribe());
        Input {
            opening: source,
            feed,
            sftp_query: None,
        }
        .open(ctx);
    }

    fn popout_source(&self, title: String) -> Option<Arc<Opening>> {
        // Preserve the exact range in the drawer, including tail pages that
        // don't start on a multiple of PAGE. Never seek on the UI thread.
        let page = match &self.snapshot.lines {
            Lines::InMemory(lines) => {
                self.opening(title, self.first, lines.iter().skip(self.first))
            }
            Lines::Indexed(_) => {
                let page = self.disk_page.as_ref()?;
                self.opening(title, page.first, page.lines.iter())
            }
        };
        Some(Arc::new(page))
    }

    fn opening(
        &self,
        title: String,
        first: usize,
        lines: impl ExactSizeIterator<Item = impl AsRef<str>>,
    ) -> Opening {
        let focus = self
            .highlighted_line()
            .filter(|line| (first..first + lines.len().min(PAGE)).contains(line));
        // A line jump, bookmark or manual page change can leave a search
        // cursor behind. Carry only an active match on the displayed page.
        let mut rank = first;
        let mut filter = None;
        let mut context = None;
        if self.selected_line.is_none()
            && self.page_request.is_none()
            && self.search.is_none()
            && let Some(matches) = &self.matches
            && let Some(cursor) = matches.selected
            && focus == Some(cursor.line)
        {
            rank = cursor.index;
            filter = Some(Arc::new(Filtered::new(
                self.query.clone(),
                matches.hits.clone(),
                self.timestamps,
            )));
            context = Some(MatchContext {
                line: cursor.line,
                return_to: rank / PAGE * PAGE,
                leading: cursor.line - first,
            });
        }
        let rows = displayed(first, lines, self.timestamps, focus.zip(filter.as_deref()));
        Opening {
            source: Source {
                title,
                snapshot: self.snapshot.clone(),
                timestamps: self.timestamps,
            },
            position: first,
            focus,
            page: Page {
                first: rank,
                rows,
                filter,
                context,
                destination: None,
            },
        }
    }
}

#[derive(Clone)]
struct Page {
    // In context mode this is the match rank, not the first neighboring line.
    // Otherwise it is the offset among results or retained lines.
    first: usize,
    rows: Rows,
    filter: Option<Arc<Filtered>>,
    context: Option<MatchContext>,
    // Set only for an explicit jump. Commit focus and clear the filter
    // together with the new page, never when the request starts.
    destination: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct MatchContext {
    line: usize,
    // The drawer and reader can show a different number of lines above a hit.
    leading: usize,
    // Remember the exact result page, including a non-aligned tail page.
    return_to: usize,
}

enum Read {
    Restore(Location),
    Search(Query),
    Matches(Arc<Filtered>, usize),
    Context {
        filter: Arc<Filtered>,
        rank: usize,
        return_to: usize,
        leading: usize,
    },
    Lines(usize),
    Jump(Jump),
}

enum Jump {
    Line(usize),
    Time(DateTime<Utc>),
}

impl Jump {
    fn page(
        self,
        lines: &Lines,
        timestamps: TimestampFormat,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Page> {
        let (line, page) = match self {
            Self::Line(line) => (line, None),
            Self::Time(time) => lines.page_at_time(time, cancel)?,
        };
        let first = line.saturating_sub(log_text::LINE_CONTEXT);
        let rows = match lines {
            Lines::InMemory(lines) => displayed(first, lines.iter().skip(first), timestamps, None),
            Lines::Indexed(index) => {
                // The timestamp lookup already fetched the page while it held the index.
                let page = match page {
                    Some(page) => page,
                    None => index.page(first, cancel)?,
                };
                displayed(page.first, page.lines.iter(), timestamps, None)
            }
        };
        Ok(Page {
            first,
            rows,
            filter: None,
            context: None,
            destination: Some(line),
        })
    }
}

impl Read {
    fn run(
        self,
        lines: &Lines,
        timestamps: TimestampFormat,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Page> {
        let (first, filter, context) = match self {
            Self::Restore(location) => return location.read(lines, timestamps, cancel),
            Self::Jump(jump) => return jump.page(lines, timestamps, cancel),
            Self::Search(query) => (
                0,
                Some(Arc::new(Filtered::search(
                    lines, &query, timestamps, cancel,
                )?)),
                None,
            ),
            Self::Matches(filter, rank) => (rank, Some(filter), None),
            Self::Context {
                filter,
                rank,
                return_to,
                leading,
            } => {
                let line = filter
                    .line_at(rank)
                    .ok_or_else(|| anyhow::anyhow!("No such log match"))?;
                (
                    rank,
                    Some(filter),
                    Some(MatchContext {
                        line,
                        return_to,
                        leading,
                    }),
                )
            }
            Self::Lines(first) => (first, None, None),
        };
        let rows = if let (Some(hits), None) = (&filter, &context) {
            hits.page(lines, first, cancel)?
        } else {
            let selected = context
                .as_ref()
                .zip(filter.as_deref())
                .map(|(ctx, hits)| (ctx.line, hits));
            let start = context.map_or(first, |ctx| ctx.line.saturating_sub(ctx.leading));
            match lines {
                Lines::InMemory(lines) => {
                    displayed(start, lines.iter().skip(start), timestamps, selected)
                }
                Lines::Indexed(index) => displayed(
                    start,
                    index.page(start, cancel)?.lines.iter(),
                    timestamps,
                    selected,
                ),
            }
        };
        Ok(Page {
            first,
            rows,
            filter,
            context,
            destination: None,
        })
    }
}

struct Reader {
    owner: Option<LocalSender<Message>>,
    reviews: std::collections::VecDeque<std::rc::Rc<review::Link>>,
    keys: keys::Bindings,
    library: saved_searches::LogLibrary,
    source: Source,
    live: live::Live,
    detail: Option<Box<entry::Entry>>,
    reference: Option<timing::Reference>,
    page: Page,
    // Keep the previous unfiltered position when narrowing a search.
    position: usize,
    focus: Option<usize>,
    query: Query,
    wrap: bool,
    jump: String,
    history: History<Location>,
    travel: Option<Travel>,
    pending: Option<Pending>,
    delay: Option<crate::ui_timer::RetryTimer>,
    error: Option<String>,
    notice: Option<String>,
    revision: u64,
}

enum Edit {
    Review(std::sync::Weak<()>, Option<review::Target>),
    RefreshReview,
    Recall(u64, Box<Location>),
    Recalled(Arc<()>, Box<Location>, Result<Arrival, String>),
    ReviewStatus(std::sync::Weak<()>, &'static str),
    Library(saved_searches::Action),
    BindNavigation,
    SetFollow(bool),
    Poll,
    Shortcut(keys::Action),
    Filter(String),
    Regex(bool),
    MatchCase(bool),
    WholeWord(bool),
    Wrap(bool),
    Page(usize),
    ToggleContext,
    Destination(String),
    Jump,
    Restore(Travel),
    Copy(copy::Choice, u64),
    MatchesReady(Arc<()>, u32, Result<String, String>),
    MatchesSaved(Arc<()>, Result<Option<usize>, String>),
    Inspect(u64),
    OpenLine(usize),
    ReferenceLine,
    ClearReference,
    Gap(Option<usize>, u64),
    FindInLog,
    RelatedId(usize),
    Detail(entry::Action),
    EntryReady(
        Arc<()>,
        usize,
        entry::Request,
        Result<Box<entry::Entry>, String>,
    ),
    SftpSearch(Arc<()>, Result<Page, String>),
    Search(Arc<()>),
    Loaded(Arc<()>, Result<Arrival, String>),
}

type Arrival = (Page, Option<Box<entry::Entry>>);

impl Source {
    fn read_location(
        &self,
        read: Read,
        marker: Option<entry::Marker>,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Arrival> {
        let page = read.run(&self.snapshot.lines, self.timestamps, cancel)?;
        let entry = marker
            .map(|mark| mark.restore(self, &page, cancel))
            .transpose()?;
        Ok((page, entry))
    }
}

impl Reader {
    fn new(source: Arc<Opening>) -> Self {
        Self {
            owner: None,
            reviews: Default::default(),
            keys: keys::Bindings::default(),
            library: saved_searches::LogLibrary::default(),
            page: source.page.clone(),
            position: source.position,
            focus: source.focus,
            source: source.source.clone(),
            live: live::Live::default(),
            detail: None,
            reference: None,
            query: source
                .page
                .filter
                .as_ref()
                .map(|filter| filter.query.clone())
                .unwrap_or_default(),
            wrap: true,
            jump: String::new(),
            history: History::default(),
            travel: None,
            pending: None,
            delay: None,
            error: None,
            notice: None,
            revision: 0,
        }
    }

    fn total(&self) -> usize {
        self.page
            .filter
            .as_ref()
            .map_or_else(|| self.source.snapshot.len(), |hits| hits.len())
    }

    fn ready(&self) -> bool {
        self.pending.is_none() && self.error.is_none()
    }

    fn toggle_context(&self) -> Option<Read> {
        let filter = self.page.filter.as_ref()?;
        if !self.ready() || self.page.rows.is_empty() {
            return None;
        }
        Some(match &self.page.context {
            Some(context) => Read::Matches(filter.clone(), context.return_to),
            None => Read::Context {
                filter: filter.clone(),
                rank: self.page.first,
                return_to: self.page.first,
                leading: log_text::LINE_CONTEXT,
            },
        })
    }

    fn navigate(&self, first: usize) -> Option<Read> {
        if !self.ready() || first >= self.total() || first == self.page.first {
            return None;
        }
        Some(match (&self.page.filter, &self.page.context) {
            (Some(filter), Some(context)) => Read::Context {
                filter: filter.clone(),
                rank: first,
                return_to: context.return_to,
                leading: log_text::LINE_CONTEXT,
            },
            (Some(filter), None) => Read::Matches(filter.clone(), first),
            (None, _) => Read::Lines(first),
        })
    }

    fn current(&self, ticket: &Arc<()>) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|job| Arc::ptr_eq(ticket, &job.ticket))
    }

    fn prepare(&mut self) -> Arc<()> {
        self.begin(None)
    }

    fn begin(&mut self, travel: Option<Travel>) -> Arc<()> {
        self.live.pause();
        self.travel = travel;
        self.delay = None;
        let ticket = Arc::new(());
        self.pending = Some(Pending {
            ticket: ticket.clone(),
            cancel: TransferCancel::default(),
        });
        self.notice = None;
        if travel.is_none() {
            self.error = None;
        }
        ticket
    }

    fn refresh(&mut self, ctx: &ComponentContext<Self>) {
        let ticket = self.prepare();
        if self.query.text.is_empty() {
            self.load(Read::Lines(self.position), ctx);
            return;
        }
        // Debounce typing before asking the shared log index for a full scan.
        let sender = ctx.sender();
        self.delay = crate::ui_timer::RetryTimer::with_next_delay(180, move || {
            sender.send(Edit::Search(ticket.clone()));
            60_000
        })
        .ok();
        if self.delay.is_none() {
            self.load(Read::Search(self.query.clone()), ctx);
        }
    }

    fn load(&mut self, read: Read, ctx: &ComponentContext<Self>) {
        self.delay = None;
        let Some(job) = &self.pending else { return };
        let ticket = job.ticket.clone();
        let cancel = job.cancel.clone();
        let source = self.source.clone();
        let marker = self
            .travel
            .and_then(|way| self.history.target(way))
            .and_then(|loc| loc.entry);
        let rejected = Edit::Loaded(
            ticket.clone(),
            Err("Log reader unavailable. Try again.".into()),
        );
        ctx.spawn_background_with_rejection(
            move |_| {
                Edit::Loaded(
                    ticket,
                    source
                        .read_location(read, marker, &cancel)
                        .map_err(|e| format!("{e:#}")),
                )
            },
            rejected,
        );
    }

    fn loaded(&mut self, ticket: Arc<()>, result: Result<Page, String>) {
        self.arrival(ticket, result.map(|page| (page, None)));
    }

    fn arrival(&mut self, ticket: Arc<()>, result: Result<Arrival, String>) {
        if !self.current(&ticket) {
            return;
        }
        self.pending = None;
        let travel = self.travel.take();
        match result {
            Ok((page, restored)) => {
                if let Some(entry) = &mut self.detail
                    && matches!(travel, Some(Travel::Visit))
                    && page.rows.is_empty()
                {
                    entry.status("No matching lines in the searchable snapshot. Check spacing in the original text.".into());
                    return;
                }
                self.error = None;
                if let Some(travel) = travel {
                    self.arrive(travel, page);
                    self.detail = restored;
                } else {
                    if page.filter.is_none() {
                        self.position = page.first;
                    }
                    self.page = page;
                }
                self.revision = self.revision.wrapping_add(1);
            }
            Err(error) if let Some(entry) = &mut self.detail => entry.status(error),
            Err(error) if travel.is_some() => self.notice = Some(error),
            Err(error) => self.error = Some(error),
        }
    }

    fn set_destination(&mut self, value: String) {
        if self.jump == value {
            return;
        }
        self.live.pause();
        if self.travel.is_some() {
            // Drop the cancel guard and reject a late reply for an edited time.
            self.pending = None;
            self.travel = None;
        }
        self.notice = None;
        self.jump = value;
    }

    fn match_input(&self) -> Option<&str> {
        self.jump.trim().strip_prefix('#')
    }

    fn time_input(&self) -> bool {
        self.match_input().is_none() && self.jump.contains(['-', ':', '['])
    }

    fn match_destination(&self, filter: &Arc<Filtered>, rank: usize) -> Read {
        // Keep the precise results page for a jump within it, including
        // a non-aligned last page. Otherwise Esc reveals the new match.
        let first = self.page.context.map_or(self.page.first, |c| c.return_to);
        let return_to = if (first..first + PAGE).contains(&rank) {
            first
        } else {
            rank / PAGE * PAGE
        };
        Read::Context {
            filter: filter.clone(),
            rank,
            return_to,
            leading: log_text::LINE_CONTEXT,
        }
    }

    fn destination(&self) -> Result<Read, String> {
        if let Some(number) = self.match_input() {
            let filter = self
                .page
                .filter
                .as_ref()
                .filter(|f| self.ready() && f.query == self.query)
                .ok_or("Filter the log before jumping to a match.")?;
            let count = filter.len();
            if count == 0 {
                return Err("No matching lines. Try another filter.".into());
            }
            let rank = number
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=count).contains(n) && number.bytes().all(|b| b.is_ascii_digit()))
                .ok_or_else(|| format!("Enter a match from #1 to #{count}."))?
                - 1;
            Ok(self.match_destination(filter, rank))
        } else if self.time_input() {
            log_text::parse_time(&self.jump).map(|time| Read::Jump(Jump::Time(time)))
        } else {
            self.jump_line().map(|line| Read::Jump(Jump::Line(line)))
        }
    }

    fn jump_line(&self) -> Result<usize, String> {
        let snapshot = &self.source.snapshot;
        log_text::line_index(&self.jump, snapshot.first, snapshot.len())
    }
}

impl Component for Reader {
    type Input = Launch;
    type Message = Edit;
    fn create(launch: &Launch, ctx: &ComponentContext<Self>) -> Self {
        let input = &launch.input;
        let mut reader = Self::new(input.opening.clone());
        reader.owner = Some(launch.owner.clone());
        reader.keys.bootstrap = Some(format!("w11term-reader-{:032x}", rand::random::<u128>()));
        if let Some(query) = &input.sftp_query
            && let Some(line) = reader.focus
        {
            reader.resume_sftp_search(query.clone(), line, ctx);
        }
        if let Some(feed) = input.feed.clone() {
            match live::Live::attach(feed, ctx.sender()) {
                Ok(live) => reader.live = live,
                Err(_) => {
                    reader.notice =
                        Some("Could not watch the sidebar. This snapshot stays fixed.".into())
                }
            }
        }
        reader
    }

    fn update(&mut self, edit: Edit, ctx: &ComponentContext<Self>) {
        if let Edit::Recall(view, location) = edit {
            self.recall(view, location, ctx);
            return;
        }
        if let Edit::Recalled(ticket, location, result) = edit {
            self.finish_recall(ticket, *location, result);
            return;
        }
        if let Edit::Review(token, target) = edit {
            self.review_entry(token, target, ctx);
            return;
        }
        if matches!(edit, Edit::RefreshReview) {
            return;
        }
        if let Edit::Library(action) = edit {
            if self.detail.is_none() {
                let was_open = self.library.is_open();
                let chosen = self.library.update(action, &self.query, ctx, Edit::Library);
                if let Some(query) = chosen
                    && (query != self.query || self.error.is_some())
                {
                    // Treat a saved search like a jump. Commit the navigation only
                    // on success so Back restores the full previous match context.
                    self.begin(Some(Travel::Visit));
                    self.load(Read::Search(query), ctx);
                }
                if was_open && !self.library.is_open() {
                    let _ = self.keys.filter.request_focus();
                }
            }
            return;
        }
        if let Some(entry) = &mut self.detail {
            match edit {
                Edit::Poll | Edit::BindNavigation | Edit::Loaded(..) => (),
                Edit::FindInLog | Edit::RelatedId(_) if self.pending.is_none() => {
                    let query = if let Edit::RelatedId(offset) = edit {
                        entry.related_id(offset)
                    } else {
                        entry.find_in_log()
                    };
                    if let Some(query) = query {
                        entry.status("Searching the captured log… Esc cancels.".into());
                        self.begin(Some(Travel::Visit));
                        self.load(Read::Search(query), ctx);
                    }
                    return;
                }
                Edit::Restore(Travel::Forward)
                    if self.pending.is_none() && self.history.can_forward() =>
                {
                    entry.status("Restoring log location…".into());
                }
                _ => {
                    self.update_detail(edit);
                    return;
                }
            }
        }
        let edit = if let Edit::Shortcut(action) = edit {
            let Some(command) = self.shortcut(action) else {
                return;
            };
            command
        } else {
            edit
        };
        match edit {
            Edit::BindNavigation => self.keys.bind_navigation(ctx),
            Edit::SftpSearch(ticket, result) if self.current(&ticket) => match result {
                Ok(page) => self.loaded(ticket, Ok(page)),
                Err(error) => {
                    self.pending = None;
                    self.query = Query::default();
                    self.notice = Some(format!(
                        "Kept the original line. Could not restore the SFTP search. {error}"
                    ));
                }
            },
            Edit::SetFollow(true) => self.resume_tail(),
            Edit::SetFollow(false) => self.live.pause(),
            Edit::ClearReference => self.reference = None,
            Edit::ReferenceLine
                if self.pending.is_none()
                    && let Some(read) = self
                        .reference
                        .and_then(|origin| origin.jump(&self.source.snapshot)) =>
            {
                self.begin(Some(Travel::Visit));
                self.load(read, ctx);
            }
            Edit::Poll => self.poll_tail(),
            Edit::Filter(text) if self.query.text != text => {
                self.query.text = text;
                self.refresh(ctx);
            }
            Edit::Regex(value) if self.query.regex != value => {
                self.query.regex = value;
                if !self.query.text.is_empty() {
                    self.refresh(ctx);
                }
            }
            Edit::MatchCase(value) if self.query.match_case != value => {
                self.query.match_case = value;
                if !self.query.text.is_empty() {
                    self.refresh(ctx);
                }
            }
            Edit::WholeWord(value) if self.query.whole_word != value => {
                self.query.whole_word = value;
                if !self.query.text.is_empty() {
                    self.refresh(ctx);
                }
            }
            Edit::Search(ticket) if self.delay.is_some() && self.current(&ticket) => {
                self.load(Read::Search(self.query.clone()), ctx)
            }
            Edit::Loaded(ticket, result) => self.arrival(ticket, result),
            Edit::Page(first) => {
                if let Some(read) = self.navigate(first) {
                    self.prepare();
                    self.load(read, ctx);
                }
            }
            Edit::ToggleContext if let Some(read) = self.toggle_context() => {
                self.prepare();
                self.load(read, ctx);
            }
            Edit::Destination(value) => self.set_destination(value),
            Edit::Gap(Some(rank), revision)
                if let Some(read) = self.gap_destination(rank, revision) =>
            {
                self.begin(Some(Travel::Visit));
                self.load(read, ctx);
            }
            Edit::Jump if self.pending.is_none() => match self.destination() {
                Err(error) => self.notice = Some(error),
                Ok(target) => {
                    self.begin(Some(Travel::Visit));
                    self.load(target, ctx);
                }
            },
            Edit::Restore(travel) => {
                if let Some((_, read)) = self.begin_restore(travel) {
                    self.load(read, ctx);
                }
            }
            Edit::Copy(choice, revision) if self.revision == revision && self.ready() => {
                self.copy(choice, ctx);
            }
            Edit::MatchesReady(ticket, sequence, result) if self.current(&ticket) => {
                self.pending = None;
                let status = match self.total() {
                    1 => "Copied the matching line".into(),
                    count => format!("Copied all {count} matching lines"),
                };
                self.finish_copy(status, sequence, result);
            }
            Edit::MatchesSaved(ticket, result) if self.current(&ticket) => {
                self.pending = None;
                self.notice = Some(match result {
                    Ok(None) => "Save canceled.".into(),
                    Ok(Some(1)) => "Saved 1 matching line.".into(),
                    Ok(Some(count)) => format!("Saved {count} matching lines."),
                    Err(error) => format!("Could not save matching lines. {error}"),
                });
            }
            Edit::Inspect(revision) if self.revision == revision && self.ready() => {
                self.request_entry(entry::Request::Inspect, ctx);
            }
            Edit::OpenLine(number) if self.ready() => {
                self.request_entry(entry::Request::Line(number), ctx);
            }
            Edit::EntryReady(ticket, line, request, result) if self.current(&ticket) => {
                self.finish_entry(line, request, result);
            }
            Edit::Wrap(value) => self.wrap = value,
            _ => (),
        }
        if self.detail.is_some() && self.library.is_open() {
            self.library.close();
        }
    }

    fn view(&self, _: &Launch, ctx: &mut ViewContext<Self>) -> View {
        self.reader_view(ctx)
    }
}
