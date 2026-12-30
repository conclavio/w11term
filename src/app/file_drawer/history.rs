use super::{
    EntryKind, FileDrawer, FolderNavigation, ListedKind, PAGE_SIZE, PreviewKind, RevealTarget,
};
use std::collections::VecDeque;

const HISTORY_LIMIT: usize = 32;

#[derive(Clone, Copy)]
pub enum HistoryDirection {
    Back,
    Forward,
    Jump(usize),
}

struct Visit {
    path: String,
    position: Option<Position>,
}

impl Visit {
    fn new(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            position: None,
        }
    }
}

pub(super) struct Position {
    filter: String,
    fuzzy: bool,
    page: usize,
    selected: Option<(String, ListedKind)>,
}

impl FileDrawer {
    fn take_position(&mut self) -> Position {
        let selected = self.selected.as_ref().and_then(|name| {
            self.page_entries()
                .find(|entry| entry.name == *name)
                .map(|entry| (name.clone(), entry.kind))
        });
        Position {
            filter: std::mem::take(&mut self.filter),
            fuzzy: self.filter_fuzzy,
            page: self.page,
            selected,
        }
    }

    // Commit the old view only once the new listing has succeeded. A failed
    // REALPATH or READDIR leaves both the visible state and history untouched.
    pub(super) fn listing_position(
        &mut self,
        path: &str,
        direction: Option<HistoryDirection>,
    ) -> Option<Position> {
        let navigation = match self.reveal {
            Some(RevealTarget::Navigation(action)) => {
                self.reveal = None;
                Some(action)
            }
            _ => None,
        };
        let old = self.directory.as_deref()?;
        if old == path && !matches!(direction, Some(HistoryDirection::Jump(_))) {
            // Only the explicit Refresh command should reselect an entry.
            // An edit or deletion can be followed by an unrelated namesake.
            return matches!(navigation, Some(FolderNavigation::Refresh))
                .then(|| self.take_position());
        }
        let child = match navigation {
            Some(FolderNavigation::Up) => super::ancestors::target(old, 1),
            Some(FolderNavigation::Ancestor(levels)) => super::ancestors::target(old, levels),
            _ => None,
        }
        .and_then(|(parent, name)| (parent == path).then(|| name.to_owned()));
        let current = self.history.current;
        if self
            .history
            .directories
            .get(current)
            .is_some_and(|visit| visit.path == old)
        {
            let position = self.take_position();
            self.history.directories[current].position = Some(position);
        }
        if let Some(name) = child {
            return Some(Position {
                filter: String::new(),
                fuzzy: false,
                page: 0,
                selected: Some((name, ListedKind::Known(EntryKind::Directory))),
            });
        }
        let index = self.history.neighbor(direction?)?;
        let destination = self.history.directories.get_mut(index)?;
        // A symlink redirect must never carry the old view to another path.
        if destination.path != path {
            return None;
        }
        destination.position.take()
    }
}

impl Position {
    pub(super) fn restore(self, drawer: &mut FileDrawer) {
        drawer.filter = self.filter;
        drawer.filter_fuzzy = self.fuzzy;
        drawer.update_matches();
        drawer.set_page(self.page);
        // Match the freshly listed name and kind, never a previous row number
        // or action. Reordering and insertions may have changed its page.
        if let Some((name, kind)) = self.selected {
            let index = drawer
                .matching_entries()
                .position(|entry| entry.name == name && entry.kind == kind);
            if let Some(index) = index {
                drawer.page = index / PAGE_SIZE;
                drawer.selected = Some(name);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct FolderHistory {
    directories: VecDeque<Visit>,
    current: usize,
    visit_start: Option<usize>,
    search_start: Option<usize>,
    visited: VecDeque<String>,
    logs: VecDeque<String>,
    files: VecDeque<(String, PreviewKind)>,
}

fn remember(paths: &mut VecDeque<String>, path: &str) {
    paths.retain(|entry| entry != path);
    paths.push_front(path.to_owned());
    paths.truncate(HISTORY_LIMIT);
}

fn reopenable(path: &str) -> bool {
    w11term::profiles::bookmark_directory(path) == Some(path)
        && super::document_path(path, None).as_deref().ok() == Some(path)
}

impl FolderHistory {
    // Files keeps its own Back/Forward history across visits. When another
    // view opens a directory, window Back should only walk entries
    // added on this visit. The next successful listing sets its start,
    // even if REALPATH resolves to the already displayed directory.
    pub(super) fn begin_visit(&mut self) {
        self.visit_start = None;
    }

    pub(super) fn has_previous_in_visit(&self) -> bool {
        self.visit_start.is_some_and(|start| self.current > start)
    }

    // A revealed result may be inside a visit. The window Back
    // arrow must stop at the result before walking the outer visit.
    pub(super) fn begin_search_reveal(&mut self) {
        self.search_start = None;
    }

    pub(super) fn at_search_reveal(&self) -> bool {
        self.search_start.is_none_or(|start| self.current <= start)
    }

    pub(super) fn recent_files(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(|(path, _)| path.as_str())
    }

    pub(super) fn recent_preview(&self, path: &str) -> Option<PreviewKind> {
        self.files
            .iter()
            .find(|(file, _)| file == path)
            .map(|(_, kind)| *kind)
    }

    pub(super) fn viewed_file(&mut self, path: &str, kind: PreviewKind) {
        if !matches!(kind, PreviewKind::Text(_) | PreviewKind::Image) || !reopenable(path) {
            return;
        }
        self.files.retain(|(file, _)| file != path);
        self.files.push_front((path.to_owned(), kind));
        self.files.truncate(HISTORY_LIMIT);
    }

    pub(super) fn recent_logs(&self) -> impl Iterator<Item = &str> {
        self.logs.iter().map(String::as_str)
    }

    pub(super) fn opened_log(&mut self, path: &str) {
        // Keep only absolute, unambiguous paths the log dialog can reopen literally.
        if reopenable(path) {
            remember(&mut self.logs, path);
        }
    }

    pub(super) fn visited(&self) -> impl Iterator<Item = &str> {
        self.visited.iter().map(String::as_str)
    }

    fn neighbor(&self, direction: HistoryDirection) -> Option<usize> {
        match direction {
            HistoryDirection::Jump(index) => {
                (index != self.current && index < self.directories.len()).then_some(index)
            }
            HistoryDirection::Back => self.current.checked_sub(1),
            HistoryDirection::Forward => {
                (self.current + 1 < self.directories.len()).then_some(self.current + 1)
            }
        }
    }

    pub(super) fn target(&self, direction: HistoryDirection) -> Option<&str> {
        self.neighbor(direction)
            .map(|index| self.directories[index].path.as_str())
    }

    /// Each history slot is a visit, even when several visits share a path.
    /// Menu positions are meaningful only on the listing revision that drew them.
    pub(super) fn destinations(&self, forward: bool) -> Vec<(String, HistoryDirection)> {
        let verb = if forward { "Forward" } else { "Back" };
        (1..=self.directories.len())
            .map_while(|distance| {
                let index = if forward {
                    self.current + distance
                } else {
                    self.current.checked_sub(distance)?
                };
                let visit = self.directories.get(index)?;
                let path = super::ancestors::display_tail(&visit.path, 46);
                let mut label = format!("{verb} {distance} · {path}");
                if let Some(saved) = &visit.position {
                    if !saved.filter.is_empty() {
                        let kind = if saved.fuzzy { "Fuzzy" } else { "Filter" };
                        let filter = super::ancestors::display_tail(&saved.filter, 22);
                        label.push_str(&format!(" · {kind} {filter}"));
                    }
                    if saved.page != 0 {
                        label.push_str(&format!(" · Page {}", saved.page + 1));
                    }
                }
                Some((label, HistoryDirection::Jump(index)))
            })
            .collect()
    }

    // Eviction and adjacent redirects both shift the return points. A
    // removed duplicate is represented by its predecessor.
    fn remove_entry(&mut self, index: usize) {
        self.directories.remove(index);
        for start in [&mut self.visit_start, &mut self.search_start]
            .into_iter()
            .flatten()
        {
            if *start >= index {
                *start = start.saturating_sub(1);
            }
        }
    }

    /// Only call after REALPATH, READDIR and parsing have all succeeded.
    pub(super) fn listed(&mut self, path: &str, direction: Option<HistoryDirection>) {
        if let Some(path) = w11term::profiles::bookmark_directory(path) {
            remember(&mut self.visited, path);
        }
        if let Some(index) = direction.and_then(|d| self.neighbor(d)) {
            self.current = index;
            if self.directories[index].path != path {
                // A saved directory can have become a symlink. Keep its newly
                // resolved path in this slot and fold any adjacent duplicate.
                self.directories[index] = Visit::new(path);
                if self.target(HistoryDirection::Back) == Some(path) {
                    self.remove_entry(self.current);
                    self.current -= 1;
                }
                if self.target(HistoryDirection::Forward) == Some(path) {
                    self.remove_entry(self.current + 1);
                }
            }
        } else if self
            .directories
            .get(self.current)
            .map(|visit| visit.path.as_str())
            != Some(path)
        {
            // If a new branch discards a return point, stop at the folder
            // the user branched from. Browsing older entries or refreshing
            // one must leave the original stop in place.
            self.directories.truncate(self.current + 1);
            self.visit_start = self.visit_start.map(|start| start.min(self.current));
            self.search_start = self.search_start.map(|start| start.min(self.current));
            if self.directories.len() == HISTORY_LIMIT {
                self.remove_entry(0);
            }
            self.directories.push_back(Visit::new(path));
            self.current = self.directories.len() - 1;
        }
        self.visit_start.get_or_insert(self.current);
        self.search_start.get_or_insert(self.current);
    }
}

#[cfg(test)]
mod tests {
    use super::{FolderHistory, HISTORY_LIMIT, HistoryDirection::*, PreviewKind};

    #[test]
    fn recent_files_keep_only_unique_reopenable_previews_and_the_last_location() {
        let mut history = FolderHistory::default();
        for i in 0..=HISTORY_LIMIT {
            history.viewed_file(&format!("/work/{i}"), PreviewKind::Text(None));
        }
        assert!(history.recent_preview("/work/0").is_none());
        let last = PreviewKind::Text(std::num::NonZeroUsize::new(9).map(Into::into));
        history.viewed_file("/work/1", last);
        history.viewed_file("/work/雪 [2].png", PreviewKind::Image);
        history.viewed_file("/tmp/../file", PreviewKind::Image);
        history.viewed_file("file", PreviewKind::Text(None));
        history.viewed_file("/temp", PreviewKind::Properties);
        history.viewed_file("/tail", PreviewKind::Tail);
        assert_eq!(history.recent_files().count(), HISTORY_LIMIT);
        assert_eq!(
            history.recent_files().take(2).collect::<Vec<_>>(),
            ["/work/雪 [2].png", "/work/1"]
        );
        assert_eq!(history.recent_preview("/work/1"), Some(last));
        assert_eq!(
            history.recent_files().filter(|p| *p == "/work/1").count(),
            1
        );
        assert_eq!(history.recent_logs().count(), 0);
    }

    #[test]
    fn recent_logs_are_literal_bounded_and_independent_of_folder_navigation() {
        let mut history = FolderHistory::default();
        history.listed("/work", None);
        for invalid in [
            "/",
            "/tmp/",
            "relative",
            "/../bad",
            "/a\nb",
            "/bad\\name",
            "/a//b",
        ] {
            history.opened_log(invalid);
        }
        assert_eq!(history.recent_logs().count(), 0);
        for i in 0..=HISTORY_LIMIT {
            history.opened_log(&format!("/logs/{i}"));
        }
        assert!(!history.recent_logs().any(|path| path == "/logs/0"));
        history.opened_log("/logs/雪 [2].log");
        history.opened_log("/logs/3");
        assert_eq!(history.recent_logs().count(), HISTORY_LIMIT);
        assert_eq!(history.recent_logs().filter(|p| *p == "/logs/3").count(), 1);
        assert_eq!(
            history.recent_logs().take(2).collect::<Vec<_>>(),
            ["/logs/3", "/logs/雪 [2].log"]
        );
        assert_eq!(history.visited().collect::<Vec<_>>(), ["/work"]);
        assert_eq!(history.target(Back), None);
    }

    #[test]
    fn visits_stay_recent_and_unique_across_history_branches() {
        let mut history = FolderHistory::default();
        history.listed("/first", None);
        history.listed("/second", None);
        history.listed("/first", Some(Back));
        history.listed("/third", None);
        assert_eq!(history.target(Forward), None);
        assert_eq!(
            history.visited().collect::<Vec<_>>(),
            ["/third", "/first", "/second"]
        );
        history.listed("/second", None);
        assert_eq!(history.target(Back), Some("/third"));
        assert_eq!(history.visited().count(), 3);
        assert_eq!(history.visited().next(), Some("/second"));
    }

    #[test]
    fn files_arrows_and_refresh_leave_health_and_search_return_points_in_place() {
        let mut history = FolderHistory::default();
        history.listed("/prior", None);
        history.begin_visit();
        history.listed("/work", None);
        history.begin_search_reveal();
        history.listed("/match", None);
        history.listed("/work", Some(Back));
        history.listed("/prior", Some(Back));
        history.listed("/prior", None);
        history.listed("/work", Some(Forward));
        assert!(!history.has_previous_in_visit());
        history.listed("/match", Some(Forward));
        assert!(history.has_previous_in_visit());
        assert!(history.at_search_reveal());

        history.listed("/work", Some(Back));
        history.listed("/new", None);
        assert!(!history.at_search_reveal());
        history.listed("/work", Some(Back));
        assert!(history.at_search_reveal());
        assert!(!history.has_previous_in_visit());
    }

    #[test]
    fn collapsing_an_older_redirect_shifts_both_return_points() {
        let mut history = FolderHistory::default();
        history.listed("/first", None);
        history.listed("/alias", None);
        history.begin_visit();
        history.listed("/work", None);
        history.begin_search_reveal();
        history.listed("/match", None);
        history.listed("/match/docs", None);
        history.listed("/match", Some(Back));
        history.listed("/work", Some(Back));
        history.listed("/first", Some(Back)); // /alias now resolves to /first
        assert_eq!(history.target(Back), None);
        history.listed("/work", Some(Forward));
        assert!(!history.has_previous_in_visit());
        history.listed("/match", Some(Forward));
        assert!(history.has_previous_in_visit());
        assert!(history.at_search_reveal());
        history.listed("/match/docs", Some(Forward));
        assert!(!history.at_search_reveal());
    }

    #[test]
    fn search_and_health_stops_move_with_a_full_history() {
        let mut history = FolderHistory::default();
        for i in 0..HISTORY_LIMIT {
            history.listed(&format!("/{i}"), None);
        }
        history.begin_visit();
        history.listed("/work", None);
        history.begin_search_reveal();
        history.listed("/work/logs", None);
        history.listed("/work/logs/today", None);
        assert!(!history.at_search_reveal());
        history.listed("/work/logs", Some(Back));
        assert!(history.at_search_reveal());
        assert!(history.has_previous_in_visit());
        history.listed("/work", Some(Back));
        assert!(!history.has_previous_in_visit());
    }

    #[test]
    fn history_evicts_oldest_and_collapses_adjacent_redirects() {
        let mut history = FolderHistory::default();
        for i in 0..=HISTORY_LIMIT {
            history.listed(&format!("/{i}"), None);
        }
        assert_eq!(history.visited().count(), HISTORY_LIMIT);
        assert!(history.visited().all(|path| path != "/0"));
        for i in (1..HISTORY_LIMIT).rev() {
            let older = format!("/{i}");
            assert_eq!(history.target(Back), Some(older.as_str()));
            history.listed(&older, Some(Back));
        }
        assert_eq!(history.target(Back), None);
        assert_eq!(history.target(Forward), Some("/2"));

        // /2 now resolves to /3. There is only one stop for their destination.
        history.listed("/3", Some(Forward));
        assert_eq!(history.target(Back), Some("/1"));
        assert_eq!(history.target(Forward), Some("/4"));
        // /1 now points to the current folder.
        history.listed("/3", Some(Back));
        assert_eq!(history.target(Back), None);
        assert_eq!(history.target(Forward), Some("/4"));
    }
}
