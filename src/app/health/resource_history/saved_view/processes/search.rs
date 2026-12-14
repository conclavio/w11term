//! Find an earlier process without knowing when it appeared in the rankings.
use super::*;
use std::cmp::Reverse;

const PAGE: usize = 8;

#[derive(Default)]
pub(in super::super) struct Search {
    query: String,
    matches: Vec<Hit>,
    page: usize,
    revision: Arc<()>,
}

struct Hit {
    identity: (u32, u64),
    name: String,
    index: usize,
    at: DateTime<FixedOffset>,
}

pub enum SearchAction {
    Filter(String),
    Page(Arc<()>, usize),
    Open(Arc<()>, usize),
}

pub(super) fn available(loaded: &Loaded) -> bool {
    loaded.source.kind() == SourceKind::Recent
        && loaded.doc.window.measured.iter().any(|s| {
            [&s.processes.cpu, &s.processes.memory]
                .into_iter()
                .flatten()
                .any(|r| !r.rows.is_empty())
        })
}

impl State {
    pub(in crate::app::health) fn has_process_filter(&self) -> bool {
        matches!(self,Self::Ready{loaded,expanded,baseline_picker:None,..}
            if expanded[PROCESSES_SECTION] && available(loaded))
    }
}

// The latest matching name may predate a rename. Keep each PID incarnation
// separate, even if its successor has exactly the same executable name.
fn find(window: &Window, query: &str) -> Vec<Hit> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let pid = query.parse::<u32>().ok();
    let terms: Vec<_> = query.split_whitespace().collect();
    let mut found = BTreeMap::new();
    for (index, (_, slot)) in window.intervals().enumerate() {
        let Some(slot) = slot else { continue };
        for ranking in [&slot.processes.cpu, &slot.processes.memory]
            .into_iter()
            .flatten()
        {
            for row in &*ranking.rows {
                let matches = pid.map_or_else(
                    || {
                        let folded = row.name.to_lowercase();
                        terms.iter().all(|term| folded.contains(term))
                    },
                    |pid| pid == row.pid,
                );
                if matches {
                    let identity = (row.pid, row.started);
                    if found
                        .get(&identity)
                        .is_none_or(|hit: &Hit| (index, ranking.at) > (hit.index, hit.at))
                    {
                        found.insert(
                            identity,
                            Hit {
                                identity,
                                name: row.name.clone(),
                                index,
                                at: ranking.at,
                            },
                        );
                    }
                }
            }
        }
    }
    let mut hits: Vec<_> = found.into_values().collect();
    hits.sort_by_key(|h| (Reverse(h.index), Reverse(h.at), h.identity));
    hits
}

impl Search {
    pub(in super::super) fn active(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn apply(&mut self, window: &Window, action: SearchAction) -> Option<Hit> {
        match action {
            SearchAction::Filter(query) if self.query != query => {
                self.matches = find(window, &query);
                self.query = query;
                self.page = 0;
                self.revision = Arc::new(());
            }
            SearchAction::Page(revision, page)
                if Arc::ptr_eq(&revision, &self.revision)
                    && page < self.matches.len().div_ceil(PAGE) =>
            {
                self.page = page;
                self.revision = Arc::new(());
            }
            SearchAction::Open(revision, index)
                if Arc::ptr_eq(&revision, &self.revision)
                    && index / PAGE == self.page
                    && index < self.matches.len() =>
            {
                let hit = self.matches.swap_remove(index);
                *self = Self::default();
                return Some(hit);
            }
            _ => {}
        }
        None
    }

    pub(super) fn field(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = visit.clone();
        TextBox::new()
            .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
            .automation_name("Search recent process rankings")
            .placeholder_text("Search all intervals by name or PID")
            .text(&self.query)
            .on_text_changed(ctx.callback(move |text| {
                Message::Health(Action::SavedProcessSearch(
                    visit.clone(),
                    SearchAction::Filter(text),
                ))
            }))
            .into()
    }

    pub(super) fn results(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        let count = self.matches.len();
        if count == 0 {
            return caption("No matching process in the recorded rankings.").into();
        }
        let pages = count.div_ceil(PAGE);
        let start = self.page * PAGE;
        let end = count.min(start + PAGE);
        let page_button = |column, label: &str, glyph: &str, page: Option<usize>| {
            let visit = visit.clone();
            let revision = self.revision.clone();
            title_tools::button(label)
                .grid_column(column)
                .width(30.)
                .height(30.)
                .is_enabled(page.is_some())
                .on_click(ctx.callback(move |_| {
                    Message::Health(Action::SavedProcessSearch(
                        visit.clone(),
                        SearchAction::Page(revision.clone(), page.unwrap_or_default()),
                    ))
                }))
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(label)),
                )
        };
        let title = if pages == 1 {
            caption("Latest match for each process").into()
        } else {
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .children((
                    caption(&format!("Matches {}–{end} of {count}", start + 1))
                        .vertical_alignment(VerticalAlignment::Center),
                    page_button(
                        1,
                        "Previous process matches",
                        "\u{e76b}",
                        self.page.checked_sub(1),
                    ),
                    page_button(
                        2,
                        "Next process matches",
                        "\u{e76c}",
                        (self.page + 1 < pages).then_some(self.page + 1),
                    ),
                ))
        };
        let rows = (start..end).map(|index| {
            let hit = &self.matches[index];
            let visit = visit.clone();
            let revision = self.revision.clone();
            let title = format!("{} · PID {}", hit.name, hit.identity.0);
            let age = (SLOTS - 1 - hit.index) as u64 * POLL.as_secs();
            let local = hit
                .at
                .with_timezone(&chrono::Local)
                .format("%H:%M:%S%.3f %:z");
            let stamp = if age == 0 {
                format!("Latest · {local}")
            } else {
                format!("{age} s before latest · {local}")
            };
            KeyedView::new(
                format!("match-{}-{}", hit.identity.0, hit.identity.1),
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                    .automation_name(format!("Open ranked process {title}"))
                    .on_click(ctx.callback(move |_| {
                        Message::Health(Action::SavedProcessSearch(
                            visit.clone(),
                            SearchAction::Open(revision.clone(), index),
                        ))
                    }))
                    .content(
                        StackPanel::new().children((
                            TextBlock::new()
                                .text(title)
                                .text_wrapping(TextWrapping::Wrap),
                            caption(&stamp),
                        )),
                    ),
            )
        });
        StackPanel::new()
            .spacing(3.)
            .children((title, StackPanel::new().keyed_children(rows)))
    }
}

impl TerminalApp {
    pub(in crate::app::health) fn search_saved_processes(
        &mut self,
        visit: &Arc<()>,
        action: SearchAction,
    ) {
        let Some(saved::ViewState::History(state)) = &mut self.health.saved else {
            return;
        };
        if !state.has_process_filter() {
            return;
        }
        if let State::Ready {
            visit: current,
            loaded,
            inspection,
            expanded,
            ..
        } = state
            && Arc::ptr_eq(visit, current)
            && let Some(hit) = loaded.process_search.apply(&loaded.doc.window, action)
        {
            loaded.tracked_process = Some(hit.identity);
            inspection.selected = hit.index;
            expanded[0] = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Window {
        let mut history = History::default();
        let start = Instant::now();
        for (i, started, name) in [
            (0, 12, "Old-Worker"),
            (1, 12, "Renamed"),
            (2, 77, "Old-Worker"),
        ] {
            history.advance(start + POLL * i, 120 + u64::from(i) * POLL.as_secs());
            history.add(Some(75), std::iter::empty(), MemoryUsage::default());
            let rows = (1..=10)
                .map(|pid| RankedProcess {
                    pid,
                    started: if pid == 2 { started } else { 1 },
                    name: if pid == 2 {
                        name.into()
                    } else {
                        format!("worker-{pid}")
                    },
                    amount: 1000,
                })
                .collect();
            let ranking = Ranking {
                at: "2026-10-03T02:01:24Z".parse().unwrap(),
                percent: 75,
                partial: false,
                rows,
            };
            history.current_slot().unwrap().processes = Peaks {
                cpu: Some(ranking.clone()),
                memory: Some(ranking),
            };
        }
        history.window()
    }

    #[test]
    fn search_groups_rankings_and_renames_but_never_pid_reuse() {
        let window = fixture();
        let hits = find(&window, " 2 ");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].identity, (2, 77));
        assert_eq!(hits[1].identity, (2, 12));
        assert_eq!(hits[1].name, "Renamed");
        assert_eq!(hits[1].index, SLOTS - 2);
        let matches = find(&window, "WORK OLD");
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[1].index, SLOTS - 3);
        assert_eq!(matches[1].name, "Old-Worker");
        assert_eq!(find(&window, "1").len(), 1);
        assert!(find(&window, " ").is_empty());
    }

    #[test]
    fn query_or_page_changes_invalidate_old_rows() {
        let window = fixture();
        let mut search = Search::default();
        search.apply(&window, SearchAction::Filter("worker".into()));
        let first = search.revision.clone();
        assert!(search.matches.len() > PAGE);
        assert!(
            search
                .apply(&window, SearchAction::Open(first.clone(), PAGE))
                .is_none()
        );
        search.apply(&window, SearchAction::Page(first.clone(), 1));
        assert_eq!(search.page, 1);
        let second = search.revision.clone();
        assert!(
            search
                .apply(&window, SearchAction::Open(first, PAGE))
                .is_none()
        );
        search.apply(&window, SearchAction::Filter("renamed".into()));
        assert_eq!(search.page, 0);
        assert!(
            search
                .apply(&window, SearchAction::Open(second, 0))
                .is_none()
        );
        let hit = search
            .apply(&window, SearchAction::Open(search.revision.clone(), 0))
            .unwrap();
        assert_eq!(hit.index, SLOTS - 2);
        assert!(!search.active());
    }
}
