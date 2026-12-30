//! Recent scrollback searches belong to one live pane and never go to disk.
use super::Find;
use std::collections::VecDeque;
use w11term::search::{SearchSnapshot, saved::Query as Entry};

const LIMIT: usize = 16;

#[derive(Default)]
pub(super) struct History {
    recent: VecDeque<Entry>,
    browsing: Option<(usize, Entry)>,
    edited: bool,
}

impl History {
    pub(super) fn reset(&mut self, edited: bool) {
        self.browsing = None;
        self.edited = edited;
    }
}

impl Find {
    pub(super) fn entry(&self) -> Entry {
        Entry {
            query: self.query.clone(),
            options: self.options(),
        }
    }

    // Commit on navigation or close, never on each change from the text box.
    // A selection or a result from another pane can seed Find without the
    // user having typed a query here.
    pub(super) fn remember(&mut self, result: Option<&SearchSnapshot>) {
        if !self.history.edited
            || self.history.browsing.is_some()
            || self.query.is_empty()
            || !result.is_some_and(|s| self.matches(s) && s.error.is_none())
        {
            return;
        }
        let entry = self.entry();
        self.history.recent.retain(|old| old != &entry);
        self.history.recent.push_front(entry);
        self.history.recent.truncate(LIMIT);
        self.history.edited = false;
    }

    pub(super) fn recall(&mut self, older: bool) -> bool {
        let entry = if older {
            let index = match &self.history.browsing {
                Some((index, _)) => index + 1,
                // Reopening Find already displays the newest search.
                None => usize::from(
                    self.history
                        .recent
                        .front()
                        .is_some_and(|e| e.query == self.query && e.options == self.options()),
                ),
            };
            let Some(entry) = self.history.recent.get(index).cloned() else {
                return false;
            };
            if let Some((cursor, _)) = &mut self.history.browsing {
                *cursor = index;
            } else {
                self.history.browsing = Some((index, self.entry()));
            }
            entry
        } else {
            let Some((index, draft)) = self.history.browsing.take() else {
                return false;
            };
            if index == 0 || (index == 1 && self.history.recent[0] == draft) {
                draft
            } else {
                self.history.browsing = Some((index - 1, draft));
                self.history.recent[index - 1].clone()
            }
        };
        self.restore_entry(entry);
        true
    }

    pub(super) fn restore_entry(&mut self, entry: Entry) {
        self.query = entry.query;
        self.sensitive = entry.options.sensitive;
        self.regex = entry.options.regex;
        self.whole_word = entry.options.whole_word;
        // Invalidate any delayed edit or selection from the previous query.
        self.epoch += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter(find: &mut Find, text: &str) {
        find.query = text.into();
        find.history.reset(true);
        find.remember(Some(&SearchSnapshot {
            query: text.into(),
            sensitive: find.sensitive,
            regex: find.regex,
            whole_word: find.whole_word,
            ..Default::default()
        }));
    }

    #[test]
    fn history_keeps_options_and_restores_an_unfinished_draft_without_wrapping() {
        let mut find = Find::default();
        enter(&mut find, "error");
        let first = find.entry();
        find.regex = true;
        find.sensitive = true;
        find.whole_word = true;
        enter(&mut find, "error");
        let second = find.entry();
        assert!(find.recall(true));
        assert_eq!(find.entry(), first);
        assert!(!find.recall(true));
        assert!(find.recall(false));
        assert_eq!(find.entry(), second);
        assert!(!find.recall(false));
        find.query = "(".into();
        find.history.reset(true);
        let draft = find.entry();
        assert!(find.recall(true));
        assert_eq!(find.entry(), second);
        assert!(find.recall(true));
        assert_eq!(find.entry(), first);
        assert!(find.recall(false));
        assert!(find.recall(false));
        assert_eq!(find.entry(), draft);
        assert_eq!(find.epoch, 6);
    }

    #[test]
    fn selection_stale_results_and_errors_never_enter_the_list() {
        let mut find = Find {
            open: true,
            ..Default::default()
        };
        enter(&mut find, "typed");
        find.history.reset(true);
        assert!(find.accept_selection(0, "selected".into()));
        let mut result = SearchSnapshot {
            query: "selected".into(),
            ..Default::default()
        };
        find.remember(Some(&result));
        find.query = "(".into();
        find.regex = true;
        find.history.reset(true);
        find.remember(Some(&result));
        result.query = find.query.clone();
        result.regex = true;
        result.error = Some("invalid".into());
        find.remember(Some(&result));
        assert!(find.recall(true));
        assert_eq!(find.query, "typed");
        assert!(!find.recall(true));
    }

    #[test]
    fn recent_searches_are_bounded_deduplicated_and_private_to_the_pane() {
        let mut find = Find::default();
        for i in 0..=LIMIT {
            enter(&mut find, &i.to_string());
        }
        enter(&mut find, "4");
        assert_eq!(find.history.recent.len(), LIMIT);
        assert_eq!(find.history.recent[0].query, "4");
        assert_eq!(find.history.recent[1].query, LIMIT.to_string());
        assert_eq!(find.history.recent.back().unwrap().query, "1");
        assert!(find.recall(true));
        enter(&mut find, "edited");
        assert!(!find.recall(false));
        assert!(find.recall(true));
        assert_eq!(find.query, "4");
        assert!(!Find::default().recall(true));
    }
}
