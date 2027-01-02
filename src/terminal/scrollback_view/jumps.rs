//! Navigation belongs to one terminal worker. Keep only stable row numbers,
//! never terminal contents. None represents the moving live edge.
use super::*;
use std::collections::VecDeque;

const LIMIT: usize = 64;
type Trail = VecDeque<Option<isize>>;

#[derive(Default)]
pub(crate) struct JumpHistory {
    screen: Option<ScrollbackView>,
    back: Trail,
    forward: Trail,
}

fn push(trail: &mut Trail, top: Option<isize>) {
    if trail.back() == Some(&top) {
        return;
    }
    if trail.len() == LIMIT {
        trail.pop_front();
    }
    trail.push_back(top);
}

fn destination(trail: &Trail, view: ScrollbackView) -> Option<(usize, Option<isize>)> {
    trail.iter().copied().enumerate().rev().find(|&(_, top)| {
        let row = top.unwrap_or(view.live);
        row != view.top && (view.oldest..=view.live).contains(&row)
    })
}

impl JumpHistory {
    pub(crate) fn record(
        &mut self,
        origin: ScrollbackTarget,
        term: &Terminal,
        connection: u64,
        offset: usize,
    ) {
        // A Find return can clamp an evicted row. A historical jump must
        // never substitute unrelated text at the new scrollback boundary.
        if origin
            .exact()
            .offset(term, connection)
            .is_none_or(|old| old == offset)
        {
            return;
        }
        if !self
            .screen
            .is_some_and(|screen| screen.same_screen(&origin.view))
        {
            self.screen = Some(origin.view);
            self.back.clear();
        }
        self.forward.clear();
        push(&mut self.back, origin.top);
    }

    pub(crate) fn navigate(
        &mut self,
        term: &Terminal,
        connection: u64,
        offset: usize,
        offered: ScrollbackView,
        forward: bool,
    ) -> Option<usize> {
        let current = ScrollbackTarget::position(term, connection, offset)?;
        if !self.screen?.same_screen(&current.view) || !offered.same_screen(&current.view) {
            return None;
        }
        let (from, to) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        let (index, top) = destination(from, current.view)?;
        let next = current.view.target(top).exact().offset(term, connection)?;
        from.truncate(index);
        push(to, current.top);
        Some(next)
    }

    pub(crate) fn decorate(&self, frame: &mut Snapshot) {
        frame.jump_directions = [false; 2];
        if let Some(screen) = self.screen
            && let Some(view) = frame.scrollback_view()
            && screen.same_screen(&view)
        {
            frame.jump_directions = [
                destination(&self.back, view).is_some(),
                destination(&self.forward, view).is_some(),
            ];
        }
    }
}

impl Snapshot {
    pub fn history_jump(&self, forward: bool) -> Option<Command> {
        if self.search.is_some() || !self.jump_directions[usize::from(forward)] {
            return None;
        }
        Some(Command::JumpHistory {
            view: self.scrollback_view()?,
            forward,
        })
    }
}
