//! At most one viewport scan runs per pane. Only the latest waiting frame matters.
use super::*;
use w11term::search::{
    MAX_QUERY_BYTES, SearchOptions,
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

enum Change {
    Toggle(Ink, Option<Query>),
    Clear,
}

pub(super) enum Slot {
    Assigned(Ink),
    Free(Ink),
}

impl State {
    fn toggle(&self, connection: u64, text: String) -> Option<Change> {
        let query = Query {
            query: text,
            options: SearchOptions {
                sensitive: true,
                ..Default::default()
            },
        };
        query.check_text().ok()?;
        Some(match self.slot(connection, &query)? {
            Slot::Assigned(ink) => Change::Toggle(ink, None),
            Slot::Free(ink) => Change::Toggle(ink, Some(query)),
        })
    }

    pub(super) fn slot(&self, connection: u64, query: &Query) -> Option<Slot> {
        // Look for an exact match before using a vacant color. Never evict
        // another search just because the user selected a new word.
        if self.connection != connection {
            return Some(Slot::Free(Ink::ALL[0]));
        }
        if let Some(ink) = Ink::ALL.into_iter().find(|&i| self.get(i) == Some(query)) {
            return Some(Slot::Assigned(ink));
        }
        Ink::ALL
            .into_iter()
            .find(|&i| self.get(i).is_none())
            .map(Slot::Free)
    }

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
            self.clear();
        }
    }

    fn clear(&mut self) {
        if !self.rules.is_empty() {
            self.rules = Rules::default();
            self.revision = Arc::new(());
            self.overlay.take();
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
    fn highlight_change(&self, shortcut: Shortcut) -> Option<(TabId, u64, Change)> {
        let (id, tab) = self.copy_mode_target()?;
        let frame = tab.session.frames.load();
        let state = &tab.find.highlights;
        let connection = frame.connection_generation;
        let change = match shortcut {
            Shortcut::ToggleSelectionHighlight => {
                let selection = self.terminal_selection(tab, &frame)?;
                let text = selection.visible_logical_line(&frame, MAX_QUERY_BYTES)?;
                state.toggle(connection, text)?
            }
            Shortcut::ClearPaneHighlights
                if state.connection == connection && !state.rules.is_empty() =>
            {
                Change::Clear
            }
            _ => return None,
        };
        Some((id, connection, change))
    }

    pub(super) fn can_change_pane_highlights(&self, shortcut: Shortcut) -> bool {
        self.highlight_change(shortcut).is_some()
    }

    pub(super) fn change_pane_highlights(
        &mut self,
        shortcut: Shortcut,
        ctx: &ComponentContext<Self>,
    ) {
        let Some((id, connection, change)) = self.highlight_change(shortcut) else {
            return;
        };
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        match change {
            Change::Clear => tab.find.highlights.clear(),
            Change::Toggle(ink, query) => tab.find.highlights.change(connection, ink, query),
        }
        tab.surface.invalidator.invalidate();
        tab.find.highlights.schedule(id, tab, ctx);
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_highlight_toggle_matches_options_and_never_overwrites_a_full_pane() {
        let mut state = State::default();
        state.change(
            4,
            Ink::Coral,
            Some(Query {
                query: "id[4]".into(),
                options: SearchOptions {
                    regex: true,
                    ..Default::default()
                },
            }),
        );
        for (text, color) in [
            ("id[4]", Ink::Mint),
            ("ID[4]", Ink::Sky),
            ("other", Ink::Violet),
        ] {
            let Some(Change::Toggle(ink, Some(q))) = state.toggle(4, text.into()) else {
                panic!()
            };
            assert_eq!(ink, color);
            assert!(q.options.sensitive && !q.options.regex && !q.options.whole_word);
            state.change(4, ink, Some(q));
        }
        assert!(state.toggle(4, "fifth".into()).is_none());
        assert!(matches!(
            state.toggle(4, "id[4]".into()),
            Some(Change::Toggle(Ink::Mint, None))
        ));
        state.change(4, Ink::Mint, None);
        assert!(matches!(
            state.toggle(4, "ID[4]".into()),
            Some(Change::Toggle(Ink::Sky, None))
        ));
        assert!(matches!(
            state.toggle(4, "next".into()),
            Some(Change::Toggle(Ink::Mint, Some(_)))
        ));
        assert!(matches!(
            state.toggle(5, "other".into()),
            Some(Change::Toggle(Ink::Coral, Some(_)))
        ));
        let pending = state.revision.clone();
        state.clear();
        assert!(!Arc::ptr_eq(&pending, &state.revision));
        assert!(state.rules.is_empty());
        assert!(state.toggle(4, "first\nsecond".into()).is_none());
    }
}
