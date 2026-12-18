use super::{Document, PAGE_LINES, Pending, results::Cursor};
use crate::app::log_navigation::Travel;
use crate::input::{LogNavigation, NavigationButtons, Shortcut};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Location {
    pub(super) first: usize,
    selected_line: Option<usize>,
    matched: Option<(u64, Cursor)>,
    occurrence: Option<(usize, usize)>,
}

#[derive(Clone, Copy)]
pub(super) struct Movement {
    pub(super) from: Location,
    pub(super) travel: Travel,
}

pub(super) struct PageRequest {
    pub(super) worker: Pending,
    pub(super) movement: Movement,
}

impl Document {
    pub(super) fn can_travel(&self) -> bool {
        self.search.is_none()
            && self.page_request.is_none()
            && self.follow.is_none()
            && !self.results.visible
    }

    pub(super) fn navigation_buttons(&self) -> NavigationButtons {
        if !self.can_travel() {
            return NavigationButtons::default();
        }
        let submit = |direction| Shortcut::SubmitHealthLog(self.search_id, direction);
        NavigationButtons {
            back: self.history.can_back().then(|| submit(LogNavigation::Back)),
            forward: self
                .history
                .can_forward()
                .then(|| submit(LogNavigation::Forward)),
        }
    }

    fn location(&self) -> Location {
        Location {
            first: self.first,
            selected_line: self.selected_line,
            matched: self
                .matches
                .as_ref()
                .and_then(|m| m.selected)
                .map(|cursor| (self.history.search(), cursor)),
            occurrence: self.occurrence.as_ref().map(|p| (p.line, p.ordinal)),
        }
    }

    pub(super) fn movement(&self, travel: Travel) -> Movement {
        // A second jump can supersede an unfinished disk read. Always depart
        // from the last page that the reader actually saw.
        let from = self
            .page_request
            .as_ref()
            .map_or_else(|| self.location(), |pending| pending.movement.from);
        Movement { from, travel }
    }

    pub(super) fn restore_location(&mut self, location: Location) {
        self.first = location.first;
        self.selected_line = location.selected_line;
        if let Some((line, ordinal)) = location.occurrence
            && let Some(position) = &mut self.occurrence
        {
            position.line = line;
            position.ordinal = ordinal;
        }
        let current = self.history.search();
        if let Some(matches) = &mut self.matches {
            matches.selected = location
                .matched
                .filter(|(search, _)| *search == current)
                .map(|(_, cursor)| cursor);
        }
        if let Some((search, cursor)) = location.matched
            && search != current
            && self.selected_line.is_none()
            && (self.first..self.first + PAGE_LINES).contains(&cursor.line)
        {
            self.selected_line = Some(cursor.line);
        }
        self.page_view.take();
        self.copy_status = None;
    }

    pub(super) fn finish_movement(&mut self, movement: Movement) {
        if let Some(location) = self.history.target(movement.travel) {
            self.restore_location(location);
        }
        self.history
            .commit(movement.from, movement.travel, self.location());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::health::inventory::log::{Hit, Matches, Snapshot};

    fn document() -> Document {
        let mut doc = Document::new(Snapshot::new("first\nsecond\nthird\n"));
        doc.query.text = "r".into();
        doc.matches = Some(Matches::new(
            doc.snapshot
                .lines
                .find(&doc.query, doc.timestamps, &Default::default())
                .unwrap(),
        ));
        doc
    }

    #[test]
    fn navigation_buttons_follow_the_document_and_suspend_in_match_results() {
        let mut doc = document();
        assert_eq!(doc.navigation_buttons(), NavigationButtons::default());
        let visit = doc.movement(Travel::Visit);
        doc.matches.as_mut().unwrap().move_to_adjacent(true);
        doc.finish_movement(visit);
        assert_eq!(
            doc.navigation_buttons(),
            NavigationButtons {
                back: Some(Shortcut::SubmitHealthLog(
                    doc.search_id,
                    LogNavigation::Back
                )),
                forward: None,
            }
        );
        doc.results.visible = true;
        assert_eq!(doc.navigation_buttons(), NavigationButtons::default());
        doc.results.visible = false;
        doc.finish_movement(doc.movement(Travel::Back));
        assert_eq!(
            doc.navigation_buttons(),
            NavigationButtons {
                back: None,
                forward: Some(Shortcut::SubmitHealthLog(
                    doc.search_id,
                    LogNavigation::Forward
                )),
            }
        );
        let other = document();
        assert_ne!(other.search_id, doc.search_id);
        assert_eq!(other.navigation_buttons(), NavigationButtons::default());
    }

    #[test]
    fn same_page_matches_restore_their_cursor_and_changed_queries_keep_only_the_line() {
        let mut doc = document();
        let visit = doc.movement(Travel::Visit);
        doc.matches.as_mut().unwrap().move_to_adjacent(true);
        doc.finish_movement(visit);
        doc.finish_movement(doc.movement(Travel::Back));
        assert_eq!(doc.selected(), Some(Hit { line: 0, byte: 2 }));
        assert_eq!(doc.copyable_line(), Some(0));
        doc.invalidate_search();
        doc.finish_movement(doc.movement(Travel::Forward));
        assert_eq!(doc.selected(), None);
        assert_eq!(doc.selected_line, Some(2));
        assert_eq!(doc.copyable_line(), Some(2));
    }

    #[test]
    fn failed_read_restores_selection_and_snapshot_replacement_starts_a_new_history() {
        let mut doc = document();
        let visit = doc.movement(Travel::Visit);
        doc.selected_line = Some(2);
        doc.finish_movement(visit);
        let back = doc.movement(Travel::Back);
        doc.selected_line = None;
        doc.restore_location(back.from);
        assert_eq!(doc.selected_line, Some(2));
        assert!(doc.history.can_back());
        assert!(!doc.history.can_forward());
        doc.replace(Snapshot::new("replacement"));
        assert!(!doc.history.can_back());
        assert!(!doc.history.can_forward());
    }
}
