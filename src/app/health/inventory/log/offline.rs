use super::*;
use crate::app::file_picker;
use crate::app::health::resource_history::saved_view::State as SavedHistoryState;
use crate::app::health::{Action as HealthAction, log_comparison, log_timeline, oom_comparison};
use chrono::{DateTime, Local, Utc};
use std::{fs::File, num::NonZeroUsize, path::PathBuf};
use w11term::{
    diagnostic_history::Kind as DiagnosticKind,
    options::LogLocation,
    ssh::health::log_snapshot::{
        Clock, Header, JOURNAL_BOOT_PREFIX, JOURNAL_SEVERITY_PREFIX, Scope,
        archive::Side,
        bookmarks as saved_bookmarks,
        file::{open_linked_snapshot_file, open_snapshot_file, reopen_snapshot_source},
        text::leading_timestamp,
    },
    ssh::health::saved::history::oom_bundle::Journal,
};
pub(in crate::app::health) const TITLE: &str = "Saved SSH log snapshot";
pub(in crate::app::health) use super::occurrences::Position;

enum BookmarkOrigin {
    Snapshot,
    Bookmark(saved_bookmarks::Digest),
    Archive {
        path: PathBuf,
        side: Side,
        expected: Option<saved_bookmarks::Digest>,
    },
    Temporary,
}

pub struct Loaded {
    archive: Option<(PathBuf, Box<log_comparison::Browser>)>,
    path: PathBuf,
    header: Header,
    snapshot: Snapshot,
    entry: Option<disk::ResolvedEntry>,
    occurrence: Option<Position>,
    bookmarks: bookmarks::State,
}

pub(in crate::app::health) struct Entry {
    pub(in crate::app::health) archive: Option<(PathBuf, Side)>,
    pub(in crate::app::health) path: PathBuf,
    pub(in crate::app::health) source: Arc<File>,
    pub(in crate::app::health) header: Header,
    pub(in crate::app::health) number: Option<usize>,
    pub(in crate::app::health) occurrence: Option<Position>,
}

impl Loaded {
    fn open(
        path: PathBuf,
        location: Option<LogLocation>,
        bookmark_origin: BookmarkOrigin,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Self> {
        let (file, header) = open_snapshot_file(&path)?;
        Self::index(path, file, header, location, bookmark_origin, cancel)
    }

    fn open_archive(
        path: PathBuf,
        side: Side,
        location: Option<LogLocation>,
        expected: Option<saved_bookmarks::Digest>,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Self> {
        // Keep the comparison and its pinned snapshots alive for the return trip.
        let (browser, entry) =
            log_comparison::Browser::open_archived_entry(path.clone(), side, cancel)?;
        let mut loaded = Self::inspect_at(entry, location, expected, cancel)?;
        loaded.archive = Some((path, browser));
        Ok(loaded)
    }

    fn inspect(entry: Entry, cancel: &TransferCancel) -> anyhow::Result<Self> {
        let line = entry
            .number
            .map(|number| {
                NonZeroUsize::new(number).context("The compared entry has no line number")
            })
            .transpose()?;
        Self::inspect_at(entry, line.map(LogLocation::Line), None, cancel)
    }

    fn inspect_at(
        entry: Entry,
        location: Option<LogLocation>,
        expected: Option<saved_bookmarks::Digest>,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Self> {
        let file = reopen_snapshot_source(&entry.source)?;
        let origin = match entry.archive {
            Some((path, side)) => BookmarkOrigin::Archive {
                path,
                side,
                expected,
            },
            // Live comparisons use display names in place of temporary file paths.
            None if entry.path.is_relative() => BookmarkOrigin::Temporary,
            None => BookmarkOrigin::Snapshot,
        };
        let mut loaded = Self::index(entry.path, file, entry.header, location, origin, cancel)?;
        loaded.occurrence = entry.occurrence;
        Ok(loaded)
    }

    fn open_timeline(
        link: log_timeline::SourceLink,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Self> {
        let (file, header) = open_linked_snapshot_file(&link.path)?;
        anyhow::ensure!(
            header.endpoint == link.endpoint && header.source == link.source,
            "The source snapshot no longer matches the timeline"
        );
        let opened = Self::index(
            link.path,
            file,
            header,
            Some(LogLocation::Line(link.line)),
            link.snapshot_digest
                .map_or(BookmarkOrigin::Snapshot, BookmarkOrigin::Bookmark),
            cancel,
        )?;
        if let Some(expected) = link.instant
            && let (Lines::Indexed(disk), Some(entry)) = (&opened.snapshot.lines, &opened.entry)
        {
            let actual = entry
                .index
                .checked_sub(disk.initial.first)
                .and_then(|index| disk.initial.lines.get(index))
                .and_then(|text| leading_timestamp(text.as_bytes()));
            anyhow::ensure!(
                actual.is_some_and(|time| time.to_utc() == expected),
                "The source entry no longer matches the timeline timestamp"
            );
        }
        Ok(opened)
    }

    fn open_timeline_time(
        link: log_timeline::TimeLink,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Self> {
        let (file, header) = link.report.open_verified_source(link.source, cancel)?;
        Self::index(
            link.report.files[link.source].path.clone(),
            file,
            header,
            Some(LogLocation::Time(link.instant)),
            BookmarkOrigin::Snapshot,
            cancel,
        )
    }

    fn index(
        path: PathBuf,
        file: File,
        header: Header,
        location: Option<LogLocation>,
        bookmark_origin: BookmarkOrigin,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Self> {
        let expected = match &bookmark_origin {
            BookmarkOrigin::Bookmark(digest) => Some(*digest),
            BookmarkOrigin::Archive { expected, .. } => *expected,
            _ => None,
        };
        let (disk, entry, digest) = disk::Snapshot::reopen(
            file,
            header.body_offset,
            header.dropped,
            location,
            expected,
            cancel,
        )?;
        let source = match bookmark_origin {
            BookmarkOrigin::Temporary => None,
            BookmarkOrigin::Archive { path, side, .. } => Some(saved_bookmarks::Source {
                side: Some(side),
                ..saved_bookmarks::Source::snapshot(path, &header)
            }),
            _ => Some(saved_bookmarks::Source::snapshot(path.clone(), &header)),
        };
        let snapshot = Snapshot {
            lines: Lines::Indexed(Arc::new(disk)),
            first: header.dropped,
            shortened: header.shortened,
            from_follow: header.scope == Scope::Retained,
        };
        Ok(Self {
            archive: None,
            path,
            header,
            snapshot,
            entry,
            occurrence: None,
            bookmarks: bookmarks::State::load(digest, source),
        })
    }
}

pub(in crate::app::health) struct State {
    phase: Phase,
    origin: Option<(Arc<()>, Origin)>,
    bookmark: Option<BookmarkRecovery>,
}

struct BookmarkRecovery {
    visit: Arc<()>,
    target: saved_bookmarks::Target,
    picking: bool,
}

enum Origin {
    Comparison(Box<log_comparison::Browser>),
    Timeline {
        browser: Box<log_timeline::Browser>,
        requested: Option<DateTime<Utc>>,
    },
    TimelineComparison {
        comparison: Box<log_timeline::Comparison>,
        requested: DateTime<Utc>,
    },
    OomBundle(Box<SavedHistoryState>),
    OomComparison(Box<oom_comparison::Browser>),
}

enum Phase {
    Loading(Pending),
    Ready(Box<Ready>),
    Failed(String),
}

struct Ready {
    path: PathBuf,
    header: Header,
    document: Document,
    opened_timestamp: Option<DateTime<Utc>>,
    bookmarks: bookmarks::State,
}

impl State {
    pub(in crate::app::health) fn return_ticket(&self) -> Option<&Arc<()>> {
        self.origin.as_ref().map(|(ticket, _)| ticket)
    }

    pub(super) fn copy_entry(&mut self, visit: &Arc<()>) {
        if let Phase::Ready(ready) = &mut self.phase {
            ready.document.copy_entry(
                visit,
                &ready.header.endpoint,
                &ready.header.source,
                Some(log_text::SnapshotRef {
                    path: &ready.path,
                    archive: ready.bookmarks.archive(),
                }),
            );
        }
    }

    pub(super) fn export_source(&self) -> Option<(&Header, &Document)> {
        match &self.phase {
            Phase::Ready(ready) => Some((&ready.header, &ready.document)),
            _ => None,
        }
    }

    pub(super) fn bookmark_report(&self, visit: &Arc<()>) -> Option<bookmark_report::Capture> {
        let Phase::Ready(ready) = &self.phase else {
            return None;
        };
        if !Arc::ptr_eq(visit, &ready.document.visit) {
            return None;
        }
        let (digest, entries) = ready.bookmarks.export_entries()?;
        Some(bookmark_report::Capture {
            path: ready.path.clone(),
            archive: ready
                .bookmarks
                .archive()
                .map(|(path, side)| (path.to_path_buf(), side)),
            header: ready.header.clone(),
            digest,
            entries,
            timestamps: ready.document.timestamps,
            log: ready.document.snapshot.index()?.clone(),
        })
    }

    pub(in crate::app::health) fn pending(&self) -> Option<Arc<()>> {
        match &self.phase {
            Phase::Loading(pending) => Some(pending.ticket.clone()),
            _ => None,
        }
    }

    pub(super) fn document(&self) -> Option<&Document> {
        match &self.phase {
            Phase::Ready(ready) => Some(&ready.document),
            _ => None,
        }
    }

    pub(in crate::app::health) fn update(
        &mut self,
        visit: &Arc<()>,
        action: Action,
        export_idle: bool,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        if let Phase::Ready(ready) = &mut self.phase {
            if let Action::Bookmark(action) = action {
                if Arc::ptr_eq(visit, &ready.document.visit) {
                    ready
                        .bookmarks
                        .update(action, &mut ready.document, export_idle, ctx);
                }
            } else {
                ready.document.update(visit, action, ctx);
            }
        }
    }

    pub(in crate::app::health) fn view(
        &self,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let body = match &self.phase {
            Phase::Loading(_) => caption("Indexing SSH log snapshot…").into(),
            Phase::Failed(error) => {
                let error = caption(&diagnostics::safe_text(error));
                if let Some(bookmark) = &self.bookmark {
                    let visit = bookmark.visit.clone();
                    StackPanel::new().spacing(5.0).children((
                        error,
                        Button::new()
                            .is_enabled(!bookmark.picking)
                            .on_click(ctx.callback(move |_| {
                                Message::Health(HealthAction::LocateSavedLogBookmark(visit.clone()))
                            }))
                            .content(if bookmark.target.side.is_some() {
                                "Locate matching comparison…"
                            } else {
                                "Locate matching snapshot…"
                            }),
                    ))
                } else {
                    error.into()
                }
            }
            Phase::Ready(ready) => {
                let requested = match &self.origin {
                    Some((_, Origin::Timeline { requested, .. })) => *requested,
                    Some((_, Origin::TimelineComparison { requested, .. })) => Some(*requested),
                    _ => None,
                };
                ready.view(requested, export_idle, ctx)
            }
        };
        let back = self.origin.as_ref().map(|(ticket, origin)| {
            let ticket = ticket.clone();
            (
                match origin {
                    Origin::Comparison(_) => "Return to SSH log comparison",
                    Origin::Timeline { .. } => "Return to SSH log timeline",
                    Origin::TimelineComparison { .. } => "Return to SSH log source comparison",
                    Origin::OomBundle(_) => "Return to SSH OOM evidence",
                    Origin::OomComparison(_) => "Return to SSH OOM evidence comparison",
                },
                ctx.callback(move |_| {
                    Message::Health(crate::app::health::Action::ReturnFromSavedLog(
                        ticket.clone(),
                    ))
                }),
            )
        });
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        TITLE,
                        "Close saved SSH log snapshot",
                        ctx.callback(|_| Message::Health(crate::app::health::Action::Close)),
                        None,
                        back,
                        ctx,
                    )),
                Border::new()
                    .grid_row(1)
                    .padding(Thickness::new(10.0, 0.0, 10.0, 10.0))
                    .content(ScrollViewer::new().content(body)),
            ))
    }
}

impl Ready {
    fn view(
        &self,
        requested: Option<DateTime<Utc>>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        use w11term::ssh::health::saved::display;
        let scope = match self.header.scope {
            Scope::Recent => caption("Recent entries"),
            Scope::Retained => caption("Retained live output"),
            Scope::SftpFile => caption(w11term::ssh::health::log_snapshot::SFTP_FILE_SCOPE),
            Scope::Range(range) => super::super::history::range_caption(range),
        };
        let clock = match self.header.clock {
            Clock::Windows => "Saved timestamps · Exporting machine’s Windows time",
            Clock::Original if self.header.scope == Scope::SftpFile => {
                "Saved timestamps · Original log timestamps"
            }
            Clock::Original => "Saved timestamps · Original server time",
        };
        let mut source = display(&self.path.to_string_lossy());
        if let Some((path, side)) = self.bookmarks.archive() {
            let archive = path.file_name().unwrap_or(path.as_os_str());
            source = format!(
                "Saved {} · {source} · {}",
                side.label(),
                display(&archive.to_string_lossy())
            );
        }
        let mut rows = vec![
            KeyedView::new("path", caption(&source)),
            KeyedView::new(
                "endpoint",
                caption(&format!("SSH {}", display(&self.header.endpoint))),
            ),
            KeyedView::new("source", caption(&display(&self.header.source))),
            KeyedView::new("scope", scope),
            KeyedView::new("clock", caption(clock)),
        ];
        if let Some(id) = &self.header.container_id {
            rows.push(KeyedView::new("container", caption(&format!("ID {id}"))));
        }
        if self.header.severity != JournalSeverity::All {
            rows.push(KeyedView::new(
                "journal-severity",
                caption(&format!(
                    "{JOURNAL_SEVERITY_PREFIX}{}",
                    self.header.severity.label()
                )),
            ));
        }
        if let Some(boot) = &self.header.boot {
            rows.push(KeyedView::new(
                "journal-boot",
                caption(&format!("{JOURNAL_BOOT_PREFIX}{}", boot.as_str())),
            ));
        }
        if let Some(round) = &self.header.watch_round {
            rows.push(KeyedView::new(
                "watch-round",
                caption(&format!(
                    "{} · Completed {}",
                    round.caption(),
                    round.local_completion()
                )),
            ));
        }
        if let Some(line) = self.document.opened_entry {
            let number = self.header.dropped + line + 1;
            rows.push(KeyedView::new(
                "opened-entry",
                caption(&format!("Opened at line {number}")),
            ));
        }
        if let Some(timestamp) = requested {
            rows.push(KeyedView::new(
                "timeline-timestamp",
                caption(&format!(
                    "Timeline entry time {}",
                    timestamp.with_timezone(&Local).to_rfc3339()
                )),
            ));
        }
        if let Some(timestamp) = self.opened_timestamp {
            rows.push(KeyedView::new(
                "opened-timestamp",
                caption(&format!(
                    "Opened at timestamp {}",
                    timestamp.with_timezone(&Local).to_rfc3339()
                )),
            ));
        }
        rows.push(KeyedView::new(
            "log-bookmarks",
            self.bookmarks.view(&self.document, export_idle, ctx),
        ));
        rows.extend(self.document.view(
            "SSH log snapshot",
            "No log entries in this snapshot",
            export_idle,
            None,
            None,
            ctx,
        ));
        StackPanel::new().spacing(5.0).keyed_children(rows)
    }
}

impl TerminalApp {
    pub(in crate::app) fn open_saved_health_log(
        &mut self,
        path: PathBuf,
        location: Option<LogLocation>,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_saved_log(
            None,
            move |cancel| Loaded::open(path, location, BookmarkOrigin::Snapshot, cancel),
            ctx,
        );
    }

    pub(in crate::app) fn open_archived_health_log(
        &mut self,
        path: PathBuf,
        side: Side,
        location: Option<LogLocation>,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_saved_log(
            None,
            move |cancel| Loaded::open_archive(path, side, location, None, cancel),
            ctx,
        );
    }

    pub(in crate::app) fn open_saved_health_log_bookmark(
        &mut self,
        target: saved_bookmarks::Target,
        ctx: &ComponentContext<Self>,
    ) {
        let recovery = target.clone();
        self.show_saved_log(
            Some(recovery),
            move |cancel| {
                let line =
                    NonZeroUsize::new(target.line).context("The bookmark has no line number")?;
                let location = Some(LogLocation::Line(line));
                match target.side {
                    Some(side) => Loaded::open_archive(
                        target.path.clone(),
                        side,
                        location,
                        Some(target.digest),
                        cancel,
                    ),
                    None => Loaded::open(
                        target.path.clone(),
                        location,
                        BookmarkOrigin::Bookmark(target.digest),
                        cancel,
                    ),
                }
                .with_context(|| format!("Opening bookmarked log {}", target.path.display()))
            },
            ctx,
        );
    }

    fn show_saved_log(
        &mut self,
        bookmark: Option<saved_bookmarks::Target>,
        load: impl FnOnce(&TransferCancel) -> anyhow::Result<Loaded> + Send + 'static,
        ctx: &ComponentContext<Self>,
    ) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        self.health.open = true;
        self.load_saved_health_log(None, bookmark, load, ctx);
    }

    pub(in crate::app::health) fn locate_saved_log_bookmark(
        &mut self,
        visit: &Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(owner) = self.keyboard.hwnd().map(|hwnd| hwnd.0 as usize) else {
            return;
        };
        let Some(saved::ViewState::Log(State {
            phase: Phase::Failed(_),
            bookmark: Some(bookmark),
            ..
        })) = &mut self.health.saved
        else {
            return;
        };
        if bookmark.picking || !Arc::ptr_eq(&bookmark.visit, visit) {
            return;
        }
        bookmark.picking = true;
        let visit = visit.clone();
        let previous = bookmark.target.path.clone();
        let archived = bookmark.target.side.is_some();
        let rejected = located(
            visit.clone(),
            Err("SSH log snapshot picker unavailable".into()),
        );
        ctx.spawn_background_with_rejection(
            move |_| {
                let picked = file_picker::pick(
                    owner,
                    file_picker::Purpose::LocateSavedLogBookmark {
                        path: previous,
                        archived,
                    },
                )
                .map(|picked| picked.map(|selected| selected.path))
                .map_err(|error| format!("{error:#}"));
                located(visit, picked)
            },
            rejected,
        );
    }

    pub(in crate::app::health) fn saved_log_bookmark_located(
        &mut self,
        visit: &Arc<()>,
        result: Result<Option<PathBuf>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(saved::ViewState::Log(State {
            phase: Phase::Failed(error),
            bookmark: Some(bookmark),
            ..
        })) = &mut self.health.saved
        else {
            return;
        };
        if !bookmark.picking || !Arc::ptr_eq(&bookmark.visit, visit) {
            return;
        }
        bookmark.picking = false;
        match result {
            Ok(Some(path)) => {
                let target = saved_bookmarks::Target {
                    path,
                    ..bookmark.target.clone()
                };
                self.open_saved_health_log_bookmark(target, ctx);
            }
            Ok(None) => {}
            Err(picker_error) => *error = picker_error,
        }
    }

    pub(in crate::app::health) fn inspect_saved_health_log(
        &mut self,
        browser: Box<log_comparison::Browser>,
        entry: Entry,
        ctx: &ComponentContext<Self>,
    ) {
        self.load_saved_health_log(
            Some(Origin::Comparison(browser)),
            None,
            move |cancel| Loaded::inspect(entry, cancel),
            ctx,
        );
    }

    pub(in crate::app::health) fn inspect_log_timeline(
        &mut self,
        browser: Box<log_timeline::Browser>,
        link: log_timeline::SourceLink,
        ctx: &ComponentContext<Self>,
    ) {
        self.load_saved_health_log(
            Some(Origin::Timeline {
                browser,
                requested: None,
            }),
            None,
            move |cancel| Loaded::open_timeline(link, cancel),
            ctx,
        );
    }

    pub(in crate::app::health) fn inspect_log_timeline_time(
        &mut self,
        browser: Box<log_timeline::Browser>,
        link: log_timeline::TimeLink,
        ctx: &ComponentContext<Self>,
    ) {
        self.load_saved_health_log(
            Some(Origin::Timeline {
                browser,
                requested: Some(link.instant),
            }),
            None,
            move |cancel| Loaded::open_timeline_time(link, cancel),
            ctx,
        );
    }

    pub(in crate::app::health) fn inspect_log_timeline_comparison(
        &mut self,
        comparison: Box<log_timeline::Comparison>,
        entry: Entry,
        requested: DateTime<Utc>,
        actual: DateTime<Utc>,
        ctx: &ComponentContext<Self>,
    ) {
        self.load_saved_health_log(
            Some(Origin::TimelineComparison {
                comparison,
                requested,
            }),
            None,
            move |cancel| {
                let mut loaded = Loaded::inspect(entry, cancel)?;
                if let Some(entry) = &mut loaded.entry {
                    entry.timestamp = Some(actual);
                }
                Ok(loaded)
            },
            ctx,
        );
    }

    pub(in crate::app::health) fn inspect_oom_bundle_journal(
        &mut self,
        visit: &Arc<()>,
        line: Option<NonZeroUsize>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(saved::ViewState::History(SavedHistoryState::Ready {
            visit: current,
            loaded,
            ..
        })) = &self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(current, visit) || self.export.pending.is_some() {
            return;
        }
        let Some((source_path, journal)) = loaded.bundle_log() else {
            return;
        };
        let Some(saved::ViewState::History(state)) = self.health.saved.take() else {
            return;
        };
        self.open_bundled_kernel_log(
            Origin::OomBundle(Box::new(state)),
            (source_path, journal),
            line,
            ctx,
        );
    }

    pub(in crate::app::health) fn inspect_oom_comparison_journal(
        &mut self,
        browser: Box<oom_comparison::Browser>,
        path: PathBuf,
        journal: Arc<Journal>,
        line: Option<NonZeroUsize>,
        ctx: &ComponentContext<Self>,
    ) {
        self.open_bundled_kernel_log(Origin::OomComparison(browser), (path, journal), line, ctx);
    }

    fn open_bundled_kernel_log(
        &mut self,
        origin: Origin,
        (source_path, journal): (PathBuf, Arc<Journal>),
        line: Option<NonZeroUsize>,
        ctx: &ComponentContext<Self>,
    ) {
        self.load_saved_health_log(
            Some(origin),
            None,
            move |cancel| {
                let mut loaded = Loaded::open(
                    journal.path(),
                    line.map(LogLocation::Line),
                    BookmarkOrigin::Temporary,
                    cancel,
                )?;
                loaded.path = source_path;
                Ok(loaded)
            },
            ctx,
        );
    }

    fn load_saved_health_log(
        &mut self,
        origin: Option<Origin>,
        bookmark: Option<saved_bookmarks::Target>,
        load: impl FnOnce(&TransferCancel) -> anyhow::Result<Loaded> + Send + 'static,
        ctx: &ComponentContext<Self>,
    ) {
        let ticket = Arc::new(());
        let cancel = TransferCancel::default();
        self.health.saved = Some(saved::ViewState::Log(State {
            phase: Phase::Loading(Pending {
                ticket: ticket.clone(),
                cancel: cancel.clone(),
            }),
            origin: origin.map(|origin| (ticket.clone(), origin)),
            bookmark: bookmark.map(|target| BookmarkRecovery {
                visit: ticket.clone(),
                target,
                picking: false,
            }),
        }));
        let rejected = loaded(
            ticket.clone(),
            Err("SSH log snapshot worker unavailable".into()),
        );
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = if cancel.is_cancelled() {
                    Ok(None)
                } else {
                    load(&cancel)
                        .map(|snapshot| Some(Box::new(snapshot)))
                        .map_err(|error| format!("{error:#}"))
                };
                loaded(ticket, result)
            },
            rejected,
        );
    }

    pub(in crate::app::health) fn return_from_saved_log(
        &mut self,
        ticket: &Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some(saved::ViewState::Log(state)) = &mut self.health.saved
            && let Some((_, origin)) = state
                .origin
                .take_if(|(current, _)| Arc::ptr_eq(current, ticket))
        {
            self.health.saved = Some(match origin {
                Origin::Comparison(browser) => {
                    saved::ViewState::LogComparison(log_comparison::State::Ready(browser))
                }
                Origin::Timeline { mut browser, .. } => {
                    browser.refresh_filter(ctx);
                    saved::ViewState::LogTimeline(log_timeline::State::Ready(browser))
                }
                Origin::TimelineComparison { comparison, .. } => {
                    saved::ViewState::LogTimeline(log_timeline::State::Comparison(comparison))
                }
                Origin::OomBundle(mut history) => {
                    if let SavedHistoryState::Ready { visit, .. } = history.as_mut() {
                        *visit = Arc::new(());
                    }
                    saved::ViewState::History(*history)
                }
                Origin::OomComparison(mut browser) => {
                    browser.renew();
                    saved::ViewState::OomComparison(oom_comparison::State::Ready(browser))
                }
            });
        }
    }

    pub(in crate::app::health) fn saved_health_log_loaded(
        &mut self,
        ticket: Arc<()>,
        result: Result<Option<Box<Loaded>>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        self.diagnostic_control
            .finish_with(&ticket, &result, |receipt, loaded| {
                if let Some(entry) = &loaded.entry {
                    receipt["line"] = (loaded.header.dropped + entry.index + 1).into();
                    if let Some(timestamp) = entry.timestamp {
                        receipt["timestamp"] = timestamp.with_timezone(&Local).to_rfc3339().into();
                    }
                }
            });
        let Some(saved::ViewState::Log(state)) = &mut self.health.saved else {
            return;
        };
        if !matches!(&state.phase, Phase::Loading(pending) if Arc::ptr_eq(&pending.ticket, &ticket))
        {
            return;
        }
        let mut remember = None;
        state.phase = match result {
            Ok(Some(loaded)) => {
                state.bookmark = None;
                let Loaded {
                    archive,
                    path,
                    header,
                    snapshot,
                    entry,
                    occurrence,
                    bookmarks,
                } = *loaded;
                if let Some((archive_path, browser)) = archive {
                    state.origin = Some((ticket, Origin::Comparison(browser)));
                    remember = Some((DiagnosticKind::HealthLogComparison, archive_path));
                } else if state.origin.is_none() {
                    remember = Some((DiagnosticKind::HealthLog, path.clone()));
                }
                let mut document = Document::new(snapshot);
                document.occurrence = occurrence;
                document.opened_entry = entry.as_ref().map(|entry| entry.index);
                Phase::Ready(Box::new(Ready {
                    path,
                    header,
                    document,
                    opened_timestamp: entry.and_then(|entry| entry.timestamp),
                    bookmarks,
                }))
            }
            Ok(None) => Phase::Failed("Opening the SSH log snapshot was canceled".into()),
            Err(error) => Phase::Failed(error),
        };
        if let Some((kind, path)) = remember {
            self.remember_diagnostic(kind, [path], ctx);
        }
    }
}

fn loaded(ticket: Arc<()>, result: Result<Option<Box<Loaded>>, String>) -> Message {
    Message::Health(crate::app::health::Action::SavedLogLoaded(ticket, result))
}

fn located(visit: Arc<()>, result: Result<Option<PathBuf>, String>) -> Message {
    Message::Health(HealthAction::SavedLogBookmarkLocated(visit, result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    #[test]
    fn archived_bookmark_checks_the_selected_member_before_opening() -> anyhow::Result<()> {
        use w11term::ssh::health::log_snapshot::comparison::Comparison;
        let directory = tempfile::tempdir()?;
        let paths = ["left", "right"].map(|name| directory.path().join(name));
        let header = "w11term SSH log snapshot\nSSH dev@example:22\nSystem journal\nRecent entries\nOriginal log timestamps\n\n";
        fs::write(&paths[0], format!("{header}first\n"))?;
        fs::write(&paths[1], format!("{header}second\n"))?;
        let cancel = TransferCancel::default();
        let comparison = Comparison::open(paths, &cancel)?;
        let archive = directory.path().join("pair.w11log");
        comparison.write_archive(&mut File::create(&archive)?, [1, 0])?;
        let error = Loaded::open_archive(
            archive,
            Side::Before,
            Some(LogLocation::Line(NonZeroUsize::MIN)),
            Some([0; 32]),
            &cancel,
        )
        .err()
        .context("A replacement log must not open at a stale bookmark")?;
        assert!(error.to_string().contains("snapshot changed"), "{error:#}");
        Ok(())
    }

    #[test]
    fn steps_through_normalized_occurrences_with_original_offsets() -> anyhow::Result<()> {
        use w11term::ssh::health::log_snapshot::comparison::{Category, Comparison};

        let directory = tempfile::tempdir()?;
        let paths = ["before", "after"].map(|name| directory.path().join(name));
        let header = "w11term SSH log snapshot\nSSH dev@example:22\nSystem journal\nRetained live output\nOriginal log timestamps\n8 earlier live lines dropped\n\n";
        fs::write(&paths[0], format!("{header}request 99 failed\n"))?;
        let mut file = File::create(&paths[1])?;
        write!(file, "{header}")?;
        for line in 0..=270 {
            match line {
                0 | 64 | 270 => writeln!(file, "2026-03-01T00:00:02Z request {line} failed\r")?,
                33 => writeln!(file, "request {} failed", "3".repeat(70_000))?,
                _ => writeln!(file, "request {line} failed later")?,
            }
        }
        drop(file);
        let cancel = TransferCancel::default();
        let model = Comparison::open_grouped(paths, Some("[0-9]+".into()), &cancel)?;
        let row = model
            .table(Category::Frequency)
            .page(0, 1, &cancel)?
            .pop()
            .unwrap();
        assert_eq!(row.message, "request * failed");
        let source = &model.captures[1];
        let loaded = Loaded::inspect(
            Entry {
                archive: None,
                path: source.path.clone(),
                source: source.file.clone(),
                header: source.header.clone(),
                number: Some(row.occurrences.last[1]),
                occurrence: Position::new(
                    &row,
                    1,
                    source.header.dropped,
                    model.grouping.as_deref(),
                    true,
                ),
            },
            &cancel,
        )?;
        let disk = loaded.snapshot.index().unwrap();
        let end = loaded.occurrence.unwrap();
        assert_eq!((end.line, end.ordinal, end.total), (270, 3, 3));
        assert!(!end.can_step(true));
        let stopped = TransferCancel::default();
        stopped.cancel();
        assert!(end.clone().step(disk, false, &stopped).is_err());
        let PageRead::Occurrence(middle, page) = end.step(disk, false, &cancel)? else {
            panic!()
        };
        assert_eq!((middle.line, middle.ordinal), (64, 2));
        assert!(page.lines[64 - page.first].ends_with("request 64 failed"));
        let PageRead::Occurrence(first, _) = middle.step(disk, false, &cancel)? else {
            panic!()
        };
        assert_eq!((first.line, first.ordinal), (0, 1));
        assert!(!first.can_step(false));
        Ok(())
    }

    #[test]
    fn inspection_uses_the_original_file_and_accounts_for_dropped_lines() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("snapshot.txt");
        let mut file = File::create(&path)?;
        writeln!(
            file,
            "w11term SSH log snapshot\nSSH dev@example:22\nSystem journal\nRetained live output\nOriginal log timestamps\n2 earlier live lines dropped\n"
        )?;
        for number in 1..=100 {
            writeln!(file, "Captured entry {number}")?;
        }
        drop(file);
        let (source, header) = open_snapshot_file(&path)?;
        fs::rename(&path, directory.path().join("original.txt"))?;
        fs::write(&path, "Replacement contents")?;

        let loaded = Loaded::inspect(
            Entry {
                archive: None,
                path,
                source: Arc::new(source),
                header,
                number: Some(42),
                occurrence: None,
            },
            &TransferCancel::default(),
        )?;
        let entry = loaded.entry.context("Missing the compared entry")?;
        assert_eq!(entry.index, 39);
        assert!(entry.timestamp.is_none());
        let document = Document::new(loaded.snapshot);
        assert_eq!(document.first, 36);
        assert_eq!(document.line(39), Some("Captured entry 40"));
        assert_eq!(document.snapshot.len(), 100);
        Ok(())
    }
}
