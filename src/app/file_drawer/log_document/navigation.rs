//! Location history for a single paused snapshot. Never retain a page, file or query here.
use super::{Page, Query, Read};
use std::collections::VecDeque;

const LIMIT: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Location {
    Page(usize),
    Line(usize),
    Match(usize, u64),
}

#[derive(Clone, Copy)]
pub(super) enum Travel {
    Visit,
    Back,
    Forward,
}

#[derive(Default)]
pub(super) struct History {
    back: VecDeque<Location>,
    forward: VecDeque<Location>,
    search: u64,
}

impl History {
    pub(super) fn location(&self, page: &Page, selected: Option<usize>) -> Location {
        if let Some(line) = selected {
            Location::Line(line)
        } else if let Some(line) = page.matched {
            Location::Match(line, self.search)
        } else {
            Location::Page(page.first)
        }
    }

    pub(super) fn new_search(&mut self) {
        self.search = self.search.wrapping_add(1);
    }

    pub(super) fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub(super) fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub(super) fn destination(&self, travel: Travel, query: Option<&Query>) -> Option<Read> {
        let to = match travel {
            Travel::Back => self.back.back()?,
            Travel::Forward => self.forward.back()?,
            Travel::Visit => return None,
        };
        Some(match *to {
            Location::Page(first) => Read::Page(first),
            Location::Match(line, search) if search == self.search && query.is_some() => {
                Read::RevisitMatch(line, query?.clone())
            }
            // Keep the row selected without silently restoring an old search.
            Location::Line(line) | Location::Match(line, _) => Read::Line(line),
        })
    }

    // Called only after a worker successfully reads the destination.
    pub(super) fn commit(&mut self, from: Location, travel: Travel, to: Location) {
        match travel {
            Travel::Visit if from == to => return,
            Travel::Visit => self.forward.clear(),
            Travel::Back => {
                self.back.pop_back();
                self.forward.push_back(from);
                return;
            }
            Travel::Forward => {
                self.forward.pop_back();
            }
        }
        self.back.push_back(from);
        if self.back.len() > LIMIT {
            self.back.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{History, LIMIT, Location::*, Query, Read, Travel::*};

    #[test]
    fn failed_reads_do_not_consume_locations_and_new_visits_branch() {
        let mut history = History::default();
        history.commit(Page(96), Visit, Line(17));
        history.commit(Line(17), Visit, Line(17));
        for _ in 0..2 {
            assert!(matches!(
                history.destination(Back, None),
                Some(Read::Page(96))
            ));
        }
        history.commit(Line(17), Back, Page(96));
        assert!(!history.can_back());
        assert!(matches!(
            history.destination(Forward, None),
            Some(Read::Line(17))
        ));
        history.commit(Page(96), Forward, Line(17));
        history.commit(Line(17), Back, Page(96));
        history.commit(Page(96), Visit, Page(0));
        assert!(!history.can_forward());
        assert!(history.can_back());
    }

    #[test]
    fn old_matches_reopen_as_line_selections_and_history_has_a_fixed_bound() {
        let mut history = History::default();
        let query = Query::default();
        history.commit(Match(50, 0), Visit, Page(0));
        assert!(matches!(
            history.destination(Back, Some(&query)),
            Some(Read::RevisitMatch(50, _))
        ));
        assert!(matches!(
            history.destination(Back, None),
            Some(Read::Line(50))
        ));
        history.new_search();
        assert!(matches!(
            history.destination(Back, Some(&query)),
            Some(Read::Line(50))
        ));
        for i in 0..LIMIT + 2 {
            history.commit(Line(i), Visit, Line(i + 1));
        }
        assert_eq!(history.back.len(), LIMIT);
        assert_eq!(history.back.front(), Some(&Line(2)));
    }
}
