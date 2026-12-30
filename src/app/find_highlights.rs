//! At most one viewport scan runs per pane. Only the latest waiting frame matters.
use super::*;
use w11term::search::{
    highlights::{Ink, Overlay, Rules},
    saved::Query,
};

#[derive(Default)]
pub(super) struct State {
    connection: u64,
    rules: Rules,
    revision: Arc<()>,
    running: RefCell<Option<Arc<()>>>,
    pub(super) overlay: Rc<RefCell<Option<Overlay>>>,
}

pub struct Ready {
    id: TabId,
    request: Arc<()>,
    revision: Arc<()>,
    overlay: Option<Overlay>,
}

impl State {
    pub(super) fn get(&self, color: Ink) -> Option<&Query> {
        self.rules.query(color)
    }

    pub(super) fn change(&mut self, connection: u64, ink: Ink, search: Option<Query>) {
        self.observe(connection);
        if let Some(search) = search {
            self.rules.assign(ink, search);
        } else {
            self.rules.remove(ink);
        }
        self.revision = Arc::new(());
        self.overlay.take();
    }

    pub(super) fn observe(&mut self, connection: u64) {
        if self.connection != connection {
            self.connection = connection;
            if !self.rules.is_empty() {
                self.rules = Rules::default();
                self.revision = Arc::new(());
                self.overlay.take();
            }
        }
    }

    pub(super) fn schedule(&self, id: TabId, tab: &LiveTab, ctx: &ComponentContext<TerminalApp>) {
        if self.rules.is_empty() || self.running.borrow().is_some() {
            return;
        }
        let frame = tab.session.frames.load();
        if frame.connection_generation != self.connection
            || self
                .overlay
                .borrow()
                .as_ref()
                .is_some_and(|old| old.generation == frame.generation)
        {
            return;
        }
        let rules = self.rules.clone();
        let request = Arc::new(());
        self.running.replace(Some(request.clone()));
        let revision = self.revision.clone();
        let rejected = Message::HighlightsReady(Ready {
            id,
            request: request.clone(),
            revision: revision.clone(),
            overlay: None,
        });
        ctx.spawn_background_with_rejection(
            move |cancel| {
                let overlay = rules.scan(&frame, || {
                    cancel.is_cancelled() || Arc::strong_count(&revision) == 1
                });
                Message::HighlightsReady(Ready {
                    id,
                    request,
                    revision,
                    overlay: Some(overlay),
                })
            },
            rejected,
        );
    }
}

impl TerminalApp {
    pub(super) fn finish_highlights(&mut self, ready: Ready, ctx: &ComponentContext<Self>) {
        let visible = self.tabs.visible(ready.id);
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get(ready.id)
        else {
            return;
        };
        let state = &tab.find.highlights;
        if state
            .running
            .borrow()
            .as_ref()
            .is_none_or(|token| !Arc::ptr_eq(token, &ready.request))
        {
            return;
        }
        state.running.take();
        let Some(overlay) = ready.overlay else { return };
        if Arc::ptr_eq(&ready.revision, &state.revision) {
            state.overlay.replace(Some(overlay));
            if visible {
                tab.surface.invalidator.invalidate();
            }
        }
        if visible {
            state.schedule(ready.id, tab, ctx);
        }
    }
}
