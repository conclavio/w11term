use super::{Page, Query, Read};
use crate::app::log_navigation::Travel;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Location {
    Page(usize),
    Line(usize),
    Match(usize, u64),
}

pub(super) type History = crate::app::log_navigation::History<Location>;

impl History {
    pub(super) fn location(&self, page: &Page, selected: Option<usize>) -> Location {
        if let Some(line) = selected {
            Location::Line(line)
        } else if let Some(line) = page.matched {
            Location::Match(line, self.search())
        } else {
            Location::Page(page.first)
        }
    }

    pub(super) fn destination(&self, travel: Travel, query: Option<&Query>) -> Option<Read> {
        Some(match (self.target(travel)?, query) {
            (Location::Page(first), _) => Read::Page(first),
            (Location::Match(line, search), Some(query)) if search == self.search() => {
                Read::RevisitMatch(line, query.clone())
            }
            // Keep the row selected without silently restoring an old search.
            (Location::Line(line) | Location::Match(line, _), _) => Read::Line(line),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{History, Location::*, Query, Read, Travel::*};

    #[test]
    fn old_matches_reopen_as_line_selections() {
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
    }
}
