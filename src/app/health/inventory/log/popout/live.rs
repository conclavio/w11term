//! One read-only watch per popout, bound to the original follow session.
//! Even when rendering falls behind, there is only one latest buffer.
use super::*;
use std::{cell::RefCell, rc::Rc};
use w11term::ssh::health::LogFollowSnapshot;

pub(super) type Feed = tokio::sync::watch::Receiver<Option<LogFollowSnapshot>>;

struct Listener {
    feed: Feed,
    active: bool,
    queued: bool,
    reveal: bool,
}

#[derive(Default)]
pub(super) struct Live {
    listener: Option<Rc<RefCell<Listener>>>,
    timer: Option<crate::ui_timer::RetryTimer>,
    ended: bool,
    pub(super) end: ElementRef<Grid>,
}

impl Live {
    pub(super) fn new(feed: Feed) -> Self {
        Self {
            listener: Some(Rc::new(RefCell::new(Listener {
                feed,
                active: false,
                queued: false,
                reveal: false,
            }))),
            ..Self::default()
        }
    }

    pub(super) fn attach(feed: Feed, sender: LocalSender<Edit>) -> windows::core::Result<Self> {
        let mut live = Self::new(feed);
        let listener = live.listener.clone().unwrap();
        let end = live.end.clone();
        live.timer = Some(crate::ui_timer::RetryTimer::with_next_delay(
            FOLLOW_POLL_MS,
            move || {
                let mut state = listener.borrow_mut();
                if state.reveal && end.request_bring_into_view() {
                    state.reveal = false;
                }
                // No redraw for an idle or paused reader. Wake it once on close,
                // even if its snapshot is frozen.
                if !state.queued
                    && state
                        .feed
                        .has_changed()
                        .map_or(true, |changed| state.active && changed)
                {
                    state.queued = sender.send(Edit::Poll);
                }
                FOLLOW_POLL_MS
            },
        )?);
        Ok(live)
    }

    pub(super) fn available(&self) -> bool {
        self.listener.is_some()
    }

    pub(super) fn following(&self) -> bool {
        self.listener
            .as_ref()
            .is_some_and(|state| state.borrow().active)
    }

    pub(super) fn ended(&self) -> bool {
        self.ended
    }

    pub(super) fn pause(&self) {
        if let Some(listener) = &self.listener {
            let mut state = listener.borrow_mut();
            state.active = false;
            state.reveal = false;
        }
    }
}

impl Reader {
    pub(super) fn resume_tail(&mut self) {
        let Some(listener) = &self.live.listener else {
            return;
        };
        if listener.borrow().active {
            return;
        }
        // Every position, search result and pending reply belongs to the
        // previous buffer. It may already have rolled out of retention.
        self.pending = None;
        self.delay = None;
        self.travel = None;
        self.history = History::default();
        self.reviews.clear();
        self.reference = None;
        self.focus = None;
        self.query.text.clear();
        self.jump.clear();
        self.error = None;
        self.notice = None;
        listener.borrow_mut().active = true;
        self.poll_tail();
    }

    pub(super) fn poll_tail(&mut self) {
        let Some(listener) = &self.live.listener else {
            return;
        };
        let mut state = listener.borrow_mut();
        state.queued = false;
        let closed = state.feed.has_changed().is_err();
        if state.active {
            // A closed watch can still hold an unread final match.
            let tail = state.feed.borrow_and_update().clone();
            self.source.snapshot = tail.map_or_else(|| Snapshot::new(""), Snapshot::tail);
            let first = self.source.snapshot.len().saturating_sub(PAGE);
            let Lines::InMemory(lines) = &self.source.snapshot.lines else {
                unreachable!()
            };
            self.position = first;
            self.page = Page {
                first,
                rows: displayed(
                    first,
                    lines.iter().skip(first),
                    self.source.timestamps,
                    None,
                ),
                filter: None,
                context: None,
                destination: None,
            };
            // Use the existing viewport while following. Its anchor may only
            // bind after the first frame, so retry on the next timer tick.
            state.reveal = !self.live.end.request_bring_into_view();
        }
        drop(state);
        if closed {
            self.live.listener = None;
            self.live.timer = None;
            self.live.ended = true;
        }
    }
}
