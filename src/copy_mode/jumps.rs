//! Copy mode owns a short trail of stable positions, never a copy of the rows.
use super::{CopyMatch, CopyMode, Point, Shape, Snapshot};
use std::collections::VecDeque;

const LIMIT: usize = 64;

#[derive(Default, Debug)]
pub(super) struct History {
    back: VecDeque<Stop>,
    forward: Vec<Stop>,
    // One worker request can be outstanding. Capture the source revision
    // before dispatch, since its rows may change while resolving the target.
    pending: Option<Stop>,
}

#[derive(Debug)]
pub(super) struct Stop {
    cursor: Point,
    anchor: Option<(Point, Shape)>,
    top: isize,
    hit: Option<CopyMatch>,
    live_top: isize,
    seqno: usize,
}

impl Stop {
    fn current(&self, frame: &Snapshot) -> bool {
        let other = self.anchor.map_or(self.cursor.row, |(p, _)| p.row);
        frame.rows_current(
            self.cursor.row.min(other),
            self.cursor.row.max(other),
            self.live_top,
            self.seqno,
        )
    }

    fn same_position(&self, mode: &CopyMode) -> bool {
        self.cursor == mode.cursor && self.anchor == mode.anchor && self.top == mode.top
    }
}

impl CopyMode {
    pub fn begin_jump(&mut self, frame: &Snapshot) {
        self.jumps.pending = Some(self.stop(frame));
    }

    pub fn cancel_jump(&mut self) {
        self.jumps.pending = None;
    }

    pub(super) fn jump_source(&mut self, frame: &Snapshot) -> Stop {
        self.jumps
            .pending
            .take()
            .unwrap_or_else(|| self.stop(frame))
    }

    pub(super) fn stop(&self, frame: &Snapshot) -> Stop {
        Stop {
            cursor: self.cursor,
            anchor: self.anchor,
            top: self.top,
            hit: self.find_hit.clone(),
            live_top: frame.first_stable_row + frame.scroll_offset as isize,
            seqno: frame.seqno,
        }
    }

    pub(super) fn remember(&mut self, from: Stop) {
        if from.same_position(self) {
            return;
        }
        self.jumps.forward.clear();
        if self.jumps.back.len() == LIMIT {
            self.jumps.back.pop_front();
        }
        self.jumps.back.push_back(from);
    }

    // A literal scan can retain 10,000 matches. Keep only one such index,
    // even if the user keeps starting new searches before leaving copy mode.
    pub(super) fn keep_scan(&mut self, active: &CopyMatch) {
        for stop in self.jumps.back.iter_mut().chain(&mut self.jumps.forward) {
            if stop
                .hit
                .as_ref()
                .is_some_and(|hit| !hit.compatible_with(active))
            {
                stop.hit = None;
            }
        }
    }

    /// Return false when the caller must discard queued actions on the old range.
    pub fn retrace(&mut self, forward: bool, count: u16, frame: &Snapshot) -> bool {
        if frame.prompt.is_some() || !self.valid(frame) {
            return false;
        }
        let mut moved = false;
        for _ in 0..count.max(1) {
            let Some(stop) = (if forward {
                std::iter::from_fn(|| self.jumps.forward.pop()).find(|s| s.current(frame))
            } else {
                std::iter::from_fn(|| self.jumps.back.pop_back()).find(|s| s.current(frame))
            }) else {
                break;
            };
            let now = self.stop(frame);
            if forward {
                self.jumps.back.push_back(now);
            } else {
                self.jumps.forward.push(now);
            }
            self.cursor = stop.cursor;
            self.anchor = stop.anchor;
            self.top = stop.top.max(frame.oldest_stable_row);
            self.find_hit = stop.hit.filter(|hit| hit.current(frame));
            moved = true;
        }
        moved
    }

    pub fn replace_with_all(&mut self, mut selected: Self, frame: &Snapshot) {
        let from = self.jump_source(frame);
        selected.original_top = self.original_top;
        selected.top = self.top.max(frame.oldest_stable_row);
        std::mem::swap(&mut selected.jumps, &mut self.jumps);
        selected.remember(from);
        *self = selected;
    }
}
