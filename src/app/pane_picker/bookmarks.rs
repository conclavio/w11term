use super::*;
use clipboard_paste::Origin;
use command_palette::{BookmarkScope, CommandId, Row};
use tokio::sync::{mpsc, oneshot};
use w11term::terminal::{BookmarkEntry, BookmarkKey, BookmarkScreen};

mod labels;
pub use labels::BookmarkLabel;
mod copy;
pub use copy::BookmarkCopy;

const TIMEOUT: Duration = Duration::from_secs(5);
const PARALLEL_PANES: usize = 4;

#[derive(Default)]
pub(super) struct State {
    report: Option<BookmarkReport>,
    stop: Option<oneshot::Sender<()>>,
    status: Option<&'static str>,
    pub(super) revealing: bool,
    editor: Option<labels::Editor>,
    epoch: Arc<()>,
    copy: Option<(Arc<BookmarkCopy>, oneshot::Sender<()>)>,
    copied: Option<(Arc<BookmarkCopy>, &'static str)>,
}

#[derive(Clone, Copy, PartialEq)]
struct Target {
    origin: Origin,
    screen: BookmarkScreen,
}

struct Request {
    target: Target,
    input: mpsc::UnboundedSender<Command>,
}

#[derive(Default)]
pub struct BookmarkReport {
    panes: Vec<(Target, Vec<BookmarkEntry>)>,
    incomplete: bool,
}

#[derive(Clone)]
pub struct Reveal {
    launch: Arc<()>,
    target: Target,
    key: BookmarkKey,
}

// Ask the terminal workers for the same bounded, concealed-text-safe
// excerpts as focused search. One slow session cannot hold the picker open.
async fn collect(requests: Vec<Request>) -> BookmarkReport {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    let mut requests = requests.into_iter().enumerate();
    let mut pending = tokio::task::JoinSet::new();
    let mut collected = Vec::new();
    let mut incomplete = false;
    loop {
        while pending.len() < PARALLEL_PANES {
            let Some((index, request)) = requests.next() else {
                break;
            };
            let (reply, receiver) = oneshot::channel();
            let screen = request.target.screen;
            if request
                .input
                .send(Command::ReadScrollbackBookmarks { screen, reply })
                .is_err()
            {
                incomplete = true;
                continue;
            }
            pending.spawn(async move { (index, request.target, receiver.await.ok().flatten()) });
        }
        match tokio::time::timeout_at(deadline, pending.join_next()).await {
            Ok(Some(Ok((index, target, Some(entries))))) => {
                collected.push((index, target, entries))
            }
            Ok(Some(_)) => incomplete = true,
            Ok(None) => break,
            Err(_) => {
                incomplete = true;
                break;
            }
        }
    }
    collected.sort_by_key(|item| item.0);
    BookmarkReport {
        panes: collected
            .into_iter()
            .map(|(_, target, entries)| (target, entries))
            .collect(),
        incomplete,
    }
}

impl Picker {
    pub(in crate::app) fn bookmark_search_ready(&self) -> bool {
        matches!(self.mode, Mode::Commands(Search::Bookmarks(_)))
            && self.bookmarks.stop.is_none()
            && !self.bookmarks.revealing
            && self.bookmarks.editor.is_none()
    }

    pub(in crate::app) fn bookmark_results_expired(&self, pane: u64, frame: &Snapshot) -> bool {
        matches!(self.mode, Mode::Commands(Search::Bookmarks(..)))
            && self.commands.rows.iter().any(|choice| {
                matches!(choice.id, CommandId::OpenScrollbackBookmark(origin, screen, key)
                    if pane == origin.pane && (frame.bookmark_screen() != Some(screen)
                        || frame.scrollback_bookmarks.binary_search(&key.row).is_err()))
            })
    }

    pub(in crate::app) fn bookmark_status(&self, app: &TerminalApp) -> Option<&'static str> {
        let Mode::Commands(Search::Bookmarks(scope)) = self.mode else {
            return None;
        };
        if let BookmarkScope::Pane(origin, screen) = scope
            && app
                .bookmark_frame(scope, Target { origin, screen })
                .is_none()
        {
            return Some(if app.refreshed_scope(scope).is_some() {
                "The pane changed. Press F5 to refresh bookmarks."
            } else {
                "The original pane is unavailable. Reopen bookmark search."
            });
        }
        self.bookmarks
            .copied
            .as_ref()
            .filter(|(request, _)| self.matches_copy(request))
            .map(|(_, status)| *status)
            .or(self.bookmarks.status)
    }
}

impl TerminalApp {
    fn bookmark_frame(
        &self,
        scope: BookmarkScope,
        target: Target,
    ) -> Option<(TabId, &LiveTab, Arc<Snapshot>)> {
        let Target { origin, screen } = target;
        let (id, tab) = self.search_target(origin.pane)?;
        if self.tabs.group_id(id) != Some(origin.group) {
            return None;
        }
        if let BookmarkScope::Pane(expected, previous) = scope
            && (self.tabs.active_id() != Some(id) || origin != expected || screen != previous)
        {
            return None;
        }
        let frame = tab.session.frames.load();
        (frame.connection_generation == origin.connection
            && frame.bookmark_screen() == Some(screen))
        .then_some((id, tab, frame))
    }

    pub(in crate::app) fn open_bookmark_search(
        &mut self,
        scope: BookmarkScope,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.is_some() {
            return;
        }
        let requests = self.bookmark_requests(scope);
        if requests.is_empty() && matches!(scope, BookmarkScope::Pane(..)) {
            return;
        }
        self.start_picker(Mode::Commands(Search::Bookmarks(scope)), ctx);
        self.read_bookmarks(requests, ctx);
    }

    // Reflow invalidates row coordinates. Accept a new epoch, never a new
    // connection, group or pane behind a focused search.
    fn refreshed_scope(&self, scope: BookmarkScope) -> Option<BookmarkScope> {
        let BookmarkScope::Pane(origin, _) = scope else {
            return Some(scope);
        };
        let (_, live) = self.search_target(origin.pane)?;
        let screen = live.session.frames.load().bookmark_screen()?;
        let current = BookmarkScope::Pane(origin, screen);
        self.bookmark_frame(current, Target { origin, screen })?;
        Some(current)
    }

    pub(in crate::app) fn refresh_bookmarks(&mut self, ctx: &ComponentContext<Self>) {
        let Some(picker) = self.picker.as_ref().filter(|p| p.bookmark_search_ready()) else {
            return;
        };
        let Mode::Commands(Search::Bookmarks(previous)) = picker.mode else {
            return;
        };
        self.focus_picker_input(0, ctx);
        let Some(scope) = self.refreshed_scope(previous) else {
            self.refresh_open_commands();
            return;
        };
        let requests = self.bookmark_requests(scope);
        self.picker.as_mut().unwrap().mode = Mode::Commands(Search::Bookmarks(scope));
        self.read_bookmarks(requests, ctx);
    }

    fn bookmark_requests(&self, scope: BookmarkScope) -> Vec<Request> {
        self.tabs
            .entries()
            .iter()
            .filter_map(|entry| {
                let Page::Terminal(live) = &entry.value.page else {
                    return None;
                };
                if matches!(scope, BookmarkScope::Pane(..))
                    && self.tabs.active_id() != Some(entry.id)
                {
                    return None;
                }
                let frame = live.session.frames.load();
                // A toggle key can be queued on the focused worker before
                // its first mark appears in the published snapshot. Queue
                // the read behind that key even if this frame looks empty.
                if frame.scrollback_bookmarks.is_empty() && self.tabs.active_id() != Some(entry.id)
                {
                    return None;
                }
                let target = Target {
                    origin: Origin {
                        pane: live.session.pane_id,
                        group: entry.group_id(),
                        connection: frame.connection_generation,
                    },
                    screen: frame.bookmark_screen()?,
                };
                self.bookmark_frame(scope, target)?;
                Some(Request {
                    target,
                    input: live.session.input.clone(),
                })
            })
            .collect()
    }

    fn read_bookmarks(&mut self, requests: Vec<Request>, ctx: &ComponentContext<Self>) {
        let picker = self.picker.as_mut().unwrap();
        picker.bookmarks.reset_copy();
        if requests.is_empty() {
            picker.bookmarks.report = Some(BookmarkReport::default());
            picker.bookmarks.status = None;
            self.refresh_open_commands();
            return;
        }
        let launch = picker.launch.clone();
        let (stop, cancelled) = oneshot::channel();
        picker.bookmarks.stop = Some(stop);
        picker.bookmarks.status = Some("Loading scrollback bookmarks…");
        let rejected = Message::BookmarksRead(launch.clone(), None);
        ctx.spawn_background_with_rejection(
            move |_| {
                Message::BookmarksRead(
                    launch,
                    text_search::wait_for_query(collect(requests), Some(cancelled)),
                )
            },
            rejected,
        );
    }

    pub(in crate::app) fn bookmarks_received(
        &mut self,
        launch: &Arc<()>,
        report: Option<BookmarkReport>,
    ) {
        let Some(picker) = self
            .picker
            .as_mut()
            .filter(|p| Arc::ptr_eq(&p.launch, launch))
        else {
            return;
        };
        picker.bookmarks.stop = None;
        picker.bookmarks.status = match &report {
            Some(report) if !report.incomplete => None,
            Some(report) if !report.panes.is_empty() => {
                Some("Some panes were unavailable. Press F5 to try again.")
            }
            _ => Some("Bookmarks are unavailable. Press F5 to try again."),
        };
        picker.bookmarks.report = report;
        self.refresh_open_commands();
    }

    pub(in crate::app) fn reveal_bookmark(
        &mut self,
        origin: Origin,
        screen: BookmarkScreen,
        key: BookmarkKey,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self.picker.as_ref().filter(|p| p.bookmark_search_ready()) else {
            return;
        };
        let Mode::Commands(Search::Bookmarks(scope)) = picker.mode else {
            return;
        };
        let target = Target { origin, screen };
        let Some((_, live, frame)) = self.bookmark_frame(scope, target) else {
            return;
        };
        if frame.scrollback_bookmarks.binary_search(&key.row).is_err() {
            return;
        }
        let reveal = Reveal {
            launch: picker.launch.clone(),
            target,
            key,
        };
        let (reply, receiver) = oneshot::channel();
        let rejected = Message::BookmarkRevealed(reveal.clone(), false);
        let task = ctx.spawn_background_with_rejection(
            move |_| {
                let accepted = text_search::wait_for_query(
                    text_search::reveal_confirmed(receiver, TIMEOUT),
                    None,
                )
                .unwrap_or(false);
                Message::BookmarkRevealed(reveal, accepted)
            },
            rejected,
        );
        if task.status() != ComponentTaskStatus::Rejected {
            let _ =
                live.session
                    .input
                    .send(Command::RevealScrollbackBookmark { screen, key, reply });
        }
        self.picker.as_mut().unwrap().bookmarks.revealing = true;
    }

    pub(in crate::app) fn bookmark_revealed(
        &mut self,
        reveal: Reveal,
        accepted: bool,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self
            .picker
            .as_mut()
            .filter(|p| Arc::ptr_eq(&p.launch, &reveal.launch))
        else {
            return;
        };
        let Mode::Commands(Search::Bookmarks(scope)) = picker.mode else {
            return;
        };
        picker.bookmarks.revealing = false;
        if accepted
            && let Some((id, _, frame)) = self.bookmark_frame(scope, reveal.target)
            && frame
                .scrollback_bookmarks
                .binary_search(&reveal.key.row)
                .is_ok()
        {
            self.focus_picker_leaf(id, ctx);
        } else {
            self.picker.as_mut().unwrap().bookmarks.status =
                Some("Could not reach this bookmark. Press F5 to refresh.");
            self.refresh_open_commands();
            self.focus_picker_input(0, ctx);
        }
    }

    pub(super) fn bookmark_rows(&self, scope: BookmarkScope, query: &str) -> Vec<Row> {
        let Some(report) = self
            .picker
            .as_ref()
            .and_then(|p| p.bookmarks.report.as_ref())
        else {
            return Vec::new();
        };
        let pattern = command_palette::query::Query::names_and_details(query);
        let mut matches = Vec::new();
        for &(target, ref entries) in &report.panes {
            let Some((id, live, frame)) = self.bookmark_frame(scope, target) else {
                continue;
            };
            let tab = self.tabs.get(id).unwrap();
            let name = tab.pane_name().map_or(&*tab.label, |name| name.as_str());
            let profile = tab.profile_name().unwrap_or_default();
            let title = self.tabs.title_for(id).map_or("", |t| t.as_str());
            let source = (scope == BookmarkScope::Window).then(|| {
                command_history::command_picker_origin(target.origin.pane, &live.source, name)
            });
            let live_row = frame
                .first_stable_row
                .saturating_add_unsigned(frame.scroll_offset);
            for entry in entries.iter().rev() {
                if frame
                    .scrollback_bookmarks
                    .binary_search(&entry.key.row)
                    .is_err()
                {
                    continue;
                }
                let label = if entry.excerpt.is_empty() {
                    "Blank line"
                } else {
                    &entry.excerpt
                };
                let position = if entry.key.row < live_row {
                    format!("{} lines back", live_row.abs_diff(entry.key.row))
                } else {
                    format!("Screen row {}", live_row.abs_diff(entry.key.row) + 1)
                };
                let fields = [(label, true), (position.as_str(), false)];
                let rank = pattern.rank_text_fields(
                    fields
                        .into_iter()
                        .chain(entry.label.as_deref().map(|name| (name, true)))
                        .chain(source.iter().flat_map(|source| {
                            [
                                (source.as_str(), false),
                                (name, true),
                                (profile, true),
                                (title, true),
                            ]
                        })),
                );
                let Some(rank) = rank else { continue };
                let chord = match &source {
                    Some(source) => format!("{source} · {position}"),
                    None => position,
                };
                matches.push((
                    rank,
                    Row {
                        id: CommandId::OpenScrollbackBookmark(
                            target.origin,
                            target.screen,
                            entry.key,
                        ),
                        label: entry
                            .label
                            .as_deref()
                            .map_or_else(|| label.to_owned(), |name| format!("{name} · {label}")),
                        chord,
                        enabled: true,
                    },
                ));
            }
        }
        matches.sort_by_key(|(rank, _)| *rank);
        matches.into_iter().map(|(_, row)| row).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn fixture(pane: u64) -> (Request, mpsc::UnboundedReceiver<Command>) {
        let (tx, _) = mpsc::unbounded_channel();
        let terminal = w11term::terminal::create(
            TerminalSize {
                cols: 80,
                rows: 24,
                ..Default::default()
            },
            tx,
        );
        let frame = Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        let (input, receiver) = mpsc::unbounded_channel();
        let target = Target {
            origin: Origin {
                pane,
                group: 1,
                connection: frame.connection_generation,
            },
            screen: frame.bookmark_screen().unwrap(),
        };
        (Request { target, input }, receiver)
    }

    #[tokio::test(start_paused = true)]
    async fn a_stalled_or_closed_pane_cannot_hide_another_panes_bookmarks() {
        let (stalled, mut slow) = fixture(3);
        let (healthy, mut live) = fixture(4);
        let (closed, gone) = fixture(5);
        drop(gone);
        let task = tokio::spawn(collect(vec![stalled, healthy, closed]));
        let Some(Command::ReadScrollbackBookmarks { reply: late, .. }) = slow.recv().await else {
            panic!()
        };
        let Some(Command::ReadScrollbackBookmarks { reply, .. }) = live.recv().await else {
            panic!()
        };
        reply
            .send(Some(vec![BookmarkEntry {
                key: BookmarkKey { row: 92, id: 1 },
                observed: Default::default(),
                label: None,
                excerpt: "ready".into(),
            }]))
            .unwrap();
        let report = task.await.unwrap();
        assert!(report.incomplete);
        assert_eq!(report.panes.len(), 1);
        assert_eq!(report.panes[0].0.origin.pane, 4);
        assert_eq!(report.panes[0].1[0].key.row, 92);
        assert!(late.is_closed());
    }

    #[tokio::test]
    async fn responses_keep_the_source_order_even_if_the_second_pane_answers_first() {
        let (a, mut first) = fixture(9);
        let (b, mut second) = fixture(2);
        let task = tokio::spawn(collect(vec![a, b]));
        for rx in [&mut second, &mut first] {
            let Some(Command::ReadScrollbackBookmarks { reply, .. }) = rx.recv().await else {
                panic!()
            };
            reply.send(Some(vec![])).unwrap();
            tokio::task::yield_now().await;
        }
        let report = task.await.unwrap();
        assert!(!report.incomplete);
        assert_eq!(
            report
                .panes
                .iter()
                .map(|(target, _)| target.origin.pane)
                .collect::<Vec<_>>(),
            [9, 2]
        );
    }
}
