use super::*;
use crate::app::log_text::{self, Query};
use std::{borrow::Cow, cell::OnceCell};
use w11term::sftp::TransferCancel;
use w11term::ssh::health::LogFollowState;

mod export;
mod time;
use time::TimestampFormat;

const PAGE_LINES: usize = 32;
const DISPLAY_COLUMNS: usize = 2048;
const MATCH_CONTEXT: usize = 3;
const FOLLOW_POLL_MS: u32 = 200;

#[derive(Clone)]
pub struct Snapshot {
    lines: Arc<[Arc<str>]>,
    first: usize,
    shortened: bool,
    from_follow: bool,
}

impl Snapshot {
    pub(super) fn new(output: &str) -> Self {
        Self {
            lines: if output.trim().is_empty() {
                Arc::default()
            } else {
                triage::display_output(output)
                    .lines()
                    .map(Arc::from)
                    .collect()
            },
            first: 0,
            shortened: false,
            from_follow: false,
        }
    }
}

#[derive(Clone)]
pub enum Action {
    StartFollow,
    Save,
    PauseFollow,
    LocalTimestamps(bool),
    Query(String),
    Regex(bool),
    MatchCase(bool),
    Find,
    Found(Arc<()>, Result<Vec<Hit>, String>),
    Match(bool),
    Page(bool),
}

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
    hits: Vec<Hit>,
    index: usize,
}

struct Follow {
    stream: LogFollow,
    _timer: Option<crate::ui_timer::RetryTimer>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hit {
    line: usize,
    byte: usize,
}

impl Matches {
    fn selected(&self) -> Option<Hit> {
        self.hits.get(self.index).copied()
    }
}

pub(super) struct Document {
    snapshot: Snapshot,
    visit: Arc<()>,
    query: Query,
    search: Option<Pending>,
    matches: Option<Matches>,
    error: Option<String>,
    first: usize,
    page_view: OnceCell<View>,
    timestamps: TimestampFormat,
    follow: Option<Follow>,
    follow_status: Option<String>,
    scroll_to_end: bool,
    end: ElementRef<Grid>,
}

impl Document {
    pub(super) fn new(snapshot: Snapshot) -> Self {
        let first = snapshot.lines.len().saturating_sub(PAGE_LINES);
        Self {
            snapshot,
            visit: Arc::new(()),
            query: Query::default(),
            search: None,
            matches: None,
            error: None,
            first,
            page_view: OnceCell::new(),
            timestamps: TimestampFormat::default(),
            follow: None,
            follow_status: None,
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
        !self.snapshot.lines.is_empty()
    }

    pub(super) fn can_follow(&self, visit: &Arc<()>) -> bool {
        Arc::ptr_eq(visit, &self.visit) && self.follow.is_none()
    }

    pub(super) fn start_follow(&mut self, stream: LogFollow, ctx: &ComponentContext<TerminalApp>) {
        self.invalidate_search();
        self.page_view.take();
        self.follow_status = Some("Starting live follow…".into());
        let sender = ctx.sender();
        let timer = crate::ui_timer::RetryTimer::with_next_delay(FOLLOW_POLL_MS, move || {
            sender.send(Message::Health(crate::app::health::Action::Poll));
            FOLLOW_POLL_MS
        })
        .ok();
        self.follow = Some(Follow {
            stream,
            _timer: timer,
        });
    }

    pub(super) fn pause_follow(&mut self) {
        if self.follow.take().is_some() {
            self.scroll_to_end = false;
            self.follow_status = Some("Live follow paused".into());
        }
    }

    pub(super) fn poll_follow(&mut self) {
        if self.scroll_to_end && self.end.request_bring_into_view() {
            self.scroll_to_end = false;
        }
        let Some(update) = self.follow.as_mut().and_then(|follow| follow.stream.poll()) else {
            return;
        };
        if let Some(snapshot) = update.snapshot
            && !Arc::ptr_eq(&self.snapshot.lines, &snapshot.lines)
        {
            self.snapshot = Snapshot {
                lines: snapshot.lines,
                first: snapshot.first,
                shortened: snapshot.shortened,
                from_follow: true,
            };
            self.first = self.snapshot.lines.len().saturating_sub(PAGE_LINES);
            self.page_view.take();
            self.scroll_to_end = true;
        }
        self.follow_status = Some(match update.state {
            LogFollowState::Starting => "Starting live follow…".into(),
            LogFollowState::Following => "Following live output".into(),
            LogFollowState::Ended => {
                self.follow = None;
                "Live log ended".into()
            }
            LogFollowState::Failed(error) => {
                self.follow = None;
                triage::display_output(&error)
            }
        });
    }

    fn invalidate_search(&mut self) {
        self.search = None;
        self.matches = None;
        self.error = None;
    }

    fn selected(&self) -> Option<Hit> {
        self.matches.as_ref().and_then(Matches::selected)
    }

    fn reveal_match(&mut self) {
        if let Some(hit) = self.selected() {
            self.first = hit.line.saturating_sub(MATCH_CONTEXT);
        }
    }

    pub(super) fn update(
        &mut self,
        visit: &Arc<()>,
        action: Action,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        if !Arc::ptr_eq(&self.visit, visit) {
            return;
        }
        if matches!(action, Action::PauseFollow) {
            self.pause_follow();
            return;
        }
        if !self.can_search() {
            return;
        }
        let before = (self.first, self.selected());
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
            Action::Find if self.search.is_none() && !self.query.text.is_empty() => {
                self.pause_follow();
                let visit = self.visit.clone();
                let ticket = Arc::new(());
                let cancel = TransferCancel::default();
                let rejected = message(super::Action::Document(
                    visit.clone(),
                    Action::Found(
                        ticket.clone(),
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
                        let found = find(&lines, &query, timestamps, &cancel)
                            .map_err(|error| format!("{error:#}"));
                        message(super::Action::Document(visit, Action::Found(ticket, found)))
                    },
                    rejected,
                );
            }
            Action::Found(ticket, result)
                if self
                    .search
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(&pending.ticket, &ticket)) =>
            {
                self.search = None;
                match result {
                    Ok(hits) => {
                        self.matches = Some(Matches { hits, index: 0 });
                        self.reveal_match();
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            Action::Match(forward) => {
                let Some(matches) = self.matches.as_mut().filter(|m| !m.hits.is_empty()) else {
                    return;
                };
                matches.index = if forward {
                    (matches.index + 1).min(matches.hits.len() - 1)
                } else {
                    matches.index.saturating_sub(1)
                };
                self.reveal_match();
            }
            Action::Page(true) if self.first + PAGE_LINES < self.snapshot.lines.len() => {
                self.pause_follow();
                self.first += PAGE_LINES;
            }
            Action::Page(false) => {
                self.pause_follow();
                self.first = self.first.saturating_sub(PAGE_LINES);
            }
            _ => {}
        }
        if before != (self.first, self.selected()) {
            self.page_view.take();
        }
    }

    pub(super) fn follow_button(&self, available: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let (name, glyph, action) = if self.follow.is_some() {
            ("Pause follow", "\u{e769}", Action::PauseFollow)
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
                    .tooltip_with(title_tools::below(name)),
            )
    }

    pub(super) fn view(&self, labels: &Labels, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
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
        let mut body = Vec::new();
        if let Some(status) = &self.follow_status {
            body.push(KeyedView::new("log-follow-status", caption(status)));
        }
        if self.snapshot.first != 0 {
            body.push(KeyedView::new(
                "log-retention",
                caption("Older lines dropped from the live buffer"),
            ));
        }
        if self.snapshot.shortened {
            body.push(KeyedView::new(
                "log-shortened",
                caption("Long live log lines are shortened"),
            ));
        }
        if !self.can_search() {
            body.push(KeyedView::new("log-empty", caption(labels.no_log)));
            return body;
        }
        let edit_query = dispatch();
        let edit_regex = dispatch();
        let edit_case = dispatch();
        let edit_timestamp_format = dispatch();
        let search_name = format!("Find in {}", labels.log_name.to_lowercase());
        let last = (self.first + PAGE_LINES).min(self.snapshot.lines.len());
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
                TextBox::new()
                    .automation_name(&search_name)
                    .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
                    .placeholder_text(search_name)
                    .text(&self.query.text)
                    .on_text_changed(ctx.callback(move |text| edit_query(Action::Query(text)))),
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
                        button(
                            "Find",
                            self.search.is_none() && !self.query.text.is_empty(),
                            Action::Find,
                        ),
                    )),
            ),
        ]);
        if let Some(matches) = &self.matches
            && let Some(hit) = matches.selected()
        {
            body.push(KeyedView::new(
                "log-match",
                caption(&format!(
                    "Match {} of {} · line {}",
                    matches.index + 1,
                    matches.hits.len(),
                    self.snapshot.first + hit.line + 1
                )),
            ));
            body.push(KeyedView::new(
                "log-match-actions",
                StackPanel::new()
                    .spacing(6.0)
                    .orientation(Orientation::Horizontal)
                    .children((
                        button("Previous match", matches.index > 0, Action::Match(false)),
                        button(
                            "Next match",
                            matches.index + 1 < matches.hits.len(),
                            Action::Match(true),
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
        } else if self.matches.is_some() {
            body.push(KeyedView::new(
                "log-search-status",
                caption("No matching lines in this snapshot"),
            ));
        }
        body.push(KeyedView::new(
            "log-range",
            caption(&format!(
                "Lines {}–{} of {}",
                self.snapshot.first + self.first + 1,
                self.snapshot.first + last,
                self.snapshot.first + self.snapshot.lines.len()
            )),
        ));
        let selected = self.selected();
        body.push(KeyedView::new(
            format!("log-{}-{selected:?}", self.first),
            self.page_view
                .get_or_init(|| {
                    let displayed: Vec<_> = self.snapshot.lines[self.first..last]
                        .iter()
                        .enumerate()
                        .map(|(offset, line)| {
                            let focus = selected.filter(|hit| hit.line == self.first + offset);
                            display_line(self.timestamps.for_line(line), focus)
                        })
                        .collect();
                    ScrollViewer::new()
                        .max_height(320.0)
                        .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
                        .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                        .content(
                            StackPanel::new().children((
                                log_text::view(
                                    labels.log_name,
                                    "ssh-inventory-log",
                                    self.snapshot.first + self.first,
                                    displayed.iter().map(|text| text.as_ref()),
                                    selected.map(|hit| self.snapshot.first + hit.line),
                                ),
                                Grid::new()
                                    .element_ref(&self.end)
                                    .height(1.0)
                                    .width(1.0)
                                    .horizontal_alignment(HorizontalAlignment::Left),
                            )),
                        )
                })
                .clone(),
        ));
        if self.snapshot.lines.len() > PAGE_LINES {
            body.push(KeyedView::new(
                "log-pages",
                StackPanel::new()
                    .spacing(6.0)
                    .orientation(Orientation::Horizontal)
                    .children((
                        button("Earlier lines", self.first > 0, Action::Page(false)),
                        button(
                            "Later lines",
                            last < self.snapshot.lines.len(),
                            Action::Page(true),
                        ),
                    )),
            ));
        }
        body
    }
}

fn display_line(line: Cow<'_, str>, focus: Option<Hit>) -> Cow<'_, str> {
    let Some((end, _)) = line.char_indices().nth(DISPLAY_COLUMNS) else {
        return line;
    };
    let Some(focus) = focus.filter(|hit| hit.byte >= end) else {
        return format!("{}…", &line[..end]).into();
    };
    let start = line[..focus.byte]
        .char_indices()
        .rev()
        .nth(80)
        .map_or(0, |(start, _)| start);
    let context = &line[start..];
    match context.char_indices().nth(DISPLAY_COLUMNS) {
        Some((end, _)) => format!("…{}…", &context[..end]).into(),
        None => format!("…{context}").into(),
    }
}

fn find(
    lines: &[Arc<str>],
    query: &Query,
    timestamps: TimestampFormat,
    cancel: &TransferCancel,
) -> anyhow::Result<Vec<Hit>> {
    let pattern = query.compile().context("Invalid log search")?;
    let mut matches = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if cancel.is_cancelled() {
            break;
        }
        if let Some(hit) = pattern.find(&timestamps.for_line(line)) {
            matches.push(Hit {
                line: index,
                byte: hit.start(),
            });
        }
    }
    Ok(matches)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_lines_across_the_capture_and_respects_search_options() {
        let snapshot = Snapshot::new("Worker [ready]\r\nworker ready\nWORKER [READY]\n");
        let mut query = Query {
            text: "[ready]".into(),
            ..Query::default()
        };
        let cancel = TransferCancel::default();
        let matching_lines = |query: &Query| {
            find(&snapshot.lines, query, TimestampFormat::Windows, &cancel)
                .unwrap()
                .into_iter()
                .map(|hit| hit.line)
                .collect::<Vec<_>>()
        };
        assert_eq!(matching_lines(&query), [0, 2]);
        query.match_case = true;
        assert_eq!(matching_lines(&query), [0]);
        query.text = "worker ready$".into();
        query.regex = true;
        assert_eq!(matching_lines(&query), [1]);
        query.text = "[".into();
        assert!(find(&snapshot.lines, &query, TimestampFormat::Windows, &cancel).is_err());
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
                .len(),
            1
        );
        assert!(
            find(&lines, &query, TimestampFormat::Windows, &cancel)
                .unwrap()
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
