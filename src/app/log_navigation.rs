//! A bounded trail of coordinates in one snapshot. Readers commit successful jumps only.
use std::collections::VecDeque;

const LIMIT: usize = 32;

#[derive(Clone, Copy)]
pub(super) enum Travel {
    Visit,
    Back,
    Forward,
}

pub(super) struct History<T> {
    back: VecDeque<T>,
    forward: VecDeque<T>,
    search: u64,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self {
            back: VecDeque::new(),
            forward: VecDeque::new(),
            search: 0,
        }
    }
}

impl<T: Clone + Eq> History<T> {
    pub(super) fn new_search(&mut self) {
        self.search = self.search.wrapping_add(1);
    }

    pub(super) fn search(&self) -> u64 {
        self.search
    }

    pub(super) fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub(super) fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub(super) fn target(&self, travel: Travel) -> Option<T> {
        match travel {
            Travel::Back => self.back.back().cloned(),
            Travel::Forward => self.forward.back().cloned(),
            Travel::Visit => None,
        }
    }

    pub(super) fn commit(&mut self, from: T, travel: Travel, to: T) {
        match travel {
            Travel::Visit if from == to => return,
            Travel::Visit => self.forward.clear(),
            Travel::Back => {
                if self.back.pop_back().is_some() {
                    self.forward.push_back(from);
                }
                return;
            }
            Travel::Forward if self.forward.pop_back().is_none() => return,
            Travel::Forward => {}
        }
        self.back.push_back(from);
        if self.back.len() > LIMIT {
            self.back.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{History, LIMIT, Travel::*};

    #[test]
    fn revisiting_a_position_is_non_destructive_until_the_read_succeeds() {
        let mut history = History::default();
        history.commit(0, Visit, 1);
        history.commit(1, Visit, 1);
        for _ in 0..2 {
            assert_eq!(history.target(Back), Some(0));
        }
        history.commit(1, Back, 0);
        assert!(!history.can_back());
        assert_eq!(history.target(Forward), Some(1));
        history.commit(0, Forward, 1);
        assert!(!history.can_forward());
        history.commit(1, Back, 0);
        history.commit(0, Visit, 2);
        assert!(history.can_back());
        assert!(!history.can_forward());
    }

    #[test]
    fn both_directions_together_remain_bounded() {
        let mut history = History::default();
        for i in 0..LIMIT + 2 {
            history.commit(i, Visit, i + 1);
        }
        assert_eq!(history.back.front(), Some(&2));
        for i in (2..LIMIT + 2).rev() {
            history.commit(i + 1, Back, i);
        }
        assert!(!history.can_back());
        assert_eq!(history.forward.len(), LIMIT);
    }
}
