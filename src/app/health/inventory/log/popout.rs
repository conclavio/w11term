//! Detached, immutable Health log reader. Keep the data alive without retaining
//! a terminal, SSH connection or follow stream.
use super::*;
use filtered::Filtered;

mod filtered;
#[cfg(test)]
mod tests;
mod view;

const PAGE: usize = PAGE_LINES;
type Rows = Vec<(usize, String)>;

#[derive(Clone)]
struct Input(Arc<Source>);

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

struct Source {
    title: String,
    snapshot: Snapshot,
    timestamps: TimestampFormat,
    first: usize,
    focus: Option<usize>,
    rows: Rows,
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
            let offset = selected
                .filter(|(row, _)| *row == i)
                .and_then(|(_, filter)| filter.match_offset(&text));
            (i, log_text::preview(text, offset).into_owned())
        })
        .collect()
}

impl Document {
    pub(super) fn open_snapshot(&self, title: String, ctx: &ComponentContext<TerminalApp>) {
        let Some(source) = self.popout_source(title) else {
            return;
        };
        let _ = ctx.open_window(View::component::<Reader>(Input(source)));
    }

    fn popout_source(&self, title: String) -> Option<Arc<Source>> {
        // Preserve the exact range in the drawer, including tail pages that
        // don't start on a multiple of PAGE. Never seek on the UI thread.
        let (first, rows) = match &self.snapshot.lines {
            Lines::InMemory(lines) => (
                self.first,
                displayed(
                    self.first,
                    lines.iter().skip(self.first),
                    self.timestamps,
                    None,
                ),
            ),
            Lines::Indexed(_) => {
                let page = self.disk_page.as_ref()?;
                (
                    page.first,
                    displayed(page.first, page.lines.iter(), self.timestamps, None),
                )
            }
        };
        let focus = self
            .highlighted_line()
            .filter(|line| (first..first + rows.len()).contains(line));
        Some(Arc::new(Source {
            title,
            snapshot: self.snapshot.clone(),
            timestamps: self.timestamps,
            first,
            focus,
            rows,
        }))
    }
}

struct Page {
    // In context mode this is the match rank, not the first neighboring line.
    // Otherwise it is the offset among results or retained lines.
    first: usize,
    rows: Rows,
    filter: Option<Arc<Filtered>>,
    context: Option<MatchContext>,
}

struct MatchContext {
    line: usize,
    // Remember the exact result page, including a non-aligned tail page.
    return_to: usize,
}

enum Read {
    Search(Query),
    Matches(Arc<Filtered>, usize),
    Context {
        filter: Arc<Filtered>,
        rank: usize,
        return_to: usize,
    },
    Lines(usize),
}

impl Read {
    fn run(
        self,
        lines: &Lines,
        timestamps: TimestampFormat,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Page> {
        let (first, filter, context) = match self {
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
            } => {
                let line = filter
                    .line_at(rank)
                    .ok_or_else(|| anyhow::anyhow!("No such log match"))?;
                (rank, Some(filter), Some(MatchContext { line, return_to }))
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
            let start = selected.map_or(first, |(line, _)| {
                line.saturating_sub(log_text::LINE_CONTEXT)
            });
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
        })
    }
}

struct Reader {
    source: Arc<Source>,
    page: Page,
    // Keep the previous unfiltered position when narrowing a search.
    position: usize,
    focus: Option<usize>,
    query: Query,
    wrap: bool,
    jump: String,
    pending: Option<Pending>,
    delay: Option<crate::ui_timer::RetryTimer>,
    error: Option<String>,
    notice: Option<String>,
    revision: u64,
}

enum Edit {
    Filter(String),
    Regex(bool),
    MatchCase(bool),
    Wrap(bool),
    Page(usize),
    ToggleContext,
    Line(String),
    Jump,
    Copy,
    Search(Arc<()>),
    Loaded(Arc<()>, Result<Page, String>),
}

impl Reader {
    fn new(source: Arc<Source>) -> Self {
        Self {
            page: Page {
                first: source.first,
                rows: source.rows.clone(),
                filter: None,
                context: None,
            },
            position: source.first,
            focus: source.focus,
            source,
            query: Query::default(),
            wrap: true,
            jump: String::new(),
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
        self.delay = None;
        let ticket = Arc::new(());
        self.pending = Some(Pending {
            ticket: ticket.clone(),
            cancel: TransferCancel::default(),
        });
        self.notice = None;
        self.error = None;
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
        let timestamps = self.source.timestamps;
        let lines = self.source.snapshot.lines.clone();
        let rejected = Edit::Loaded(
            ticket.clone(),
            Err("Log reader unavailable. Try again.".into()),
        );
        ctx.spawn_background_with_rejection(
            move |_| {
                Edit::Loaded(
                    ticket,
                    read.run(&lines, timestamps, &cancel)
                        .map_err(|e| format!("{e:#}")),
                )
            },
            rejected,
        );
    }

    fn loaded(&mut self, ticket: Arc<()>, result: Result<Page, String>) {
        if !self.current(&ticket) {
            return;
        }
        self.pending = None;
        match result {
            Ok(page) => {
                if page.filter.is_none() {
                    self.position = page.first;
                }
                self.page = page;
                self.revision = self.revision.wrapping_add(1);
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn jump_line(&self) -> Result<usize, String> {
        let snapshot = &self.source.snapshot;
        log_text::original_line_index(
            self.jump.trim().parse().ok(),
            snapshot.first,
            snapshot.len(),
        )
    }
}

impl Component for Reader {
    type Input = Input;
    type Message = Edit;
    fn create(input: &Input, _: &ComponentContext<Self>) -> Self {
        Self::new(input.0.clone())
    }

    fn update(&mut self, edit: Edit, ctx: &ComponentContext<Self>) {
        match edit {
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
            Edit::Search(ticket) if self.delay.is_some() && self.current(&ticket) => {
                self.load(Read::Search(self.query.clone()), ctx)
            }
            Edit::Loaded(ticket, result) => self.loaded(ticket, result),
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
            Edit::Line(value) => {
                if self.jump != value {
                    self.notice = None;
                }
                self.jump = value;
            }
            Edit::Jump => match self.jump_line() {
                Err(error) => self.notice = Some(error),
                Ok(line) => {
                    self.query.text.clear();
                    self.focus = Some(line);
                    self.jump.clear();
                    self.prepare();
                    self.load(
                        Read::Lines(line.saturating_sub(log_text::LINE_CONTEXT)),
                        ctx,
                    );
                }
            },
            Edit::Copy if self.ready() && !self.page.rows.is_empty() => {
                let text = self
                    .page
                    .rows
                    .iter()
                    .map(|(_, s)| s.as_str())
                    .collect::<Vec<_>>()
                    .join("\r\n");
                self.notice = Some(match w11term::clipboard::write(&text) {
                    Ok(()) if self.page.rows.len() == 1 => "Copied the displayed line".into(),
                    Ok(()) => format!("Copied {} displayed lines", self.page.rows.len()),
                    Err(error) => format!("Could not copy this page. {error:#}"),
                });
            }
            Edit::Wrap(value) => self.wrap = value,
            _ => (),
        }
    }

    fn view(&self, _: &Input, ctx: &mut ViewContext<Self>) -> View {
        self.reader_view(ctx)
    }
}
