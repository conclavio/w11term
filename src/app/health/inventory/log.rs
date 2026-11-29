use super::*;
use crate::app::log_text::{self, Query};
use std::{borrow::Cow, cell::OnceCell};
use w11term::sftp::TransferCancel;

const PAGE_LINES: usize = 32;
const DISPLAY_COLUMNS: usize = 2048;
const MATCH_CONTEXT: usize = 3;

pub struct Snapshot(Arc<[Box<str>]>);

impl Snapshot {
    pub(super) fn new(output: &str) -> Self {
        Self(if output.trim().is_empty() {
            Arc::default()
        } else {
            triage::display_output(output)
                .lines()
                .map(Box::from)
                .collect()
        })
    }
}

#[derive(Clone)]
pub enum Action {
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
}

impl Document {
    pub(super) fn new(snapshot: Snapshot) -> Self {
        let first = snapshot.0.len().saturating_sub(PAGE_LINES);
        Self {
            snapshot,
            visit: Arc::new(()),
            query: Query::default(),
            search: None,
            matches: None,
            error: None,
            first,
            page_view: OnceCell::new(),
        }
    }

    pub(super) fn replace(&mut self, snapshot: Snapshot) {
        let mut next = Self::new(snapshot);
        next.query = std::mem::take(&mut self.query);
        *self = next;
    }

    pub(super) fn can_search(&self) -> bool {
        !self.snapshot.0.is_empty()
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
        if !Arc::ptr_eq(&self.visit, visit) || !self.can_search() {
            return;
        }
        let before = (self.first, self.selected());
        match action {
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
                let lines = self.snapshot.0.clone();
                let query = self.query.clone();
                ctx.spawn_background_with_rejection(
                    move |_| {
                        let found =
                            find(&lines, &query, &cancel).map_err(|error| format!("{error:#}"));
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
            Action::Page(true) if self.first + PAGE_LINES < self.snapshot.0.len() => {
                self.first += PAGE_LINES;
            }
            Action::Page(false) => {
                self.first = self.first.saturating_sub(PAGE_LINES);
            }
            _ => {}
        }
        if before != (self.first, self.selected()) {
            self.page_view.take();
        }
    }

    pub(super) fn view(&self, labels: &Labels, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        if !self.can_search() {
            return vec![KeyedView::new("log-empty", caption(labels.no_log))];
        }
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
        let edit_query = dispatch();
        let edit_regex = dispatch();
        let edit_case = dispatch();
        let search_name = format!("Find in {}", labels.log_name.to_lowercase());
        let last = (self.first + PAGE_LINES).min(self.snapshot.0.len());
        let mut body = vec![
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
        ];
        if let Some(matches) = &self.matches
            && let Some(hit) = matches.selected()
        {
            body.push(KeyedView::new(
                "log-match",
                caption(&format!(
                    "Match {} of {} · line {}",
                    matches.index + 1,
                    matches.hits.len(),
                    hit.line + 1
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
                self.first + 1,
                last,
                self.snapshot.0.len()
            )),
        ));
        let selected = self.selected();
        body.push(KeyedView::new(
            format!("log-{}-{selected:?}", self.first),
            self.page_view
                .get_or_init(|| {
                    let displayed: Vec<_> = self.snapshot.0[self.first..last]
                        .iter()
                        .enumerate()
                        .map(|(offset, line)| {
                            let focus = selected.filter(|hit| hit.line == self.first + offset);
                            display_line(line, focus)
                        })
                        .collect();
                    ScrollViewer::new()
                        .max_height(320.0)
                        .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
                        .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                        .content(log_text::view(
                            labels.log_name,
                            "ssh-inventory-log",
                            self.first,
                            displayed.iter().map(|text| text.as_ref()),
                            selected.map(|hit| hit.line),
                        ))
                })
                .clone(),
        ));
        if self.snapshot.0.len() > PAGE_LINES {
            body.push(KeyedView::new(
                "log-pages",
                StackPanel::new()
                    .spacing(6.0)
                    .orientation(Orientation::Horizontal)
                    .children((
                        button("Earlier lines", self.first > 0, Action::Page(false)),
                        button(
                            "Later lines",
                            last < self.snapshot.0.len(),
                            Action::Page(true),
                        ),
                    )),
            ));
        }
        body
    }
}

fn display_line(line: &str, focus: Option<Hit>) -> Cow<'_, str> {
    let Some((end, _)) = line.char_indices().nth(DISPLAY_COLUMNS) else {
        return Cow::Borrowed(line);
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

fn find(lines: &[Box<str>], query: &Query, cancel: &TransferCancel) -> anyhow::Result<Vec<Hit>> {
    let pattern = query.compile().context("Invalid log search")?;
    let mut matches = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if cancel.is_cancelled() {
            break;
        }
        if let Some(hit) = pattern.find(line) {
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
            find(&snapshot.0, query, &cancel)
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
        assert!(find(&snapshot.0, &query, &cancel).is_err());
    }

    #[test]
    fn long_unicode_lines_show_context_around_matches_beyond_the_preview() {
        let prefix = "雪".repeat(DISPLAY_COLUMNS * 2);
        let text = format!("{prefix} ERROR finished");
        let preview = display_line(
            &text,
            Some(Hit {
                line: 0,
                byte: prefix.len() + 1,
            }),
        );
        assert!(preview.starts_with("…雪") && preview.ends_with(" ERROR finished"));
        assert!(preview.chars().count() < DISPLAY_COLUMNS);
    }
}
