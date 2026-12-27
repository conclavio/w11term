//! Keep model input separate from the local SSH target and visit. A refresh
//! changes the reading, and can also change which unit an alias resolves to.
use super::*;
use std::sync::Weak;
use w11term::openrouter::Task;

#[derive(Clone)]
pub struct Source {
    origin: clipboard_paste::Origin,
    visit: Weak<()>,
    target: InventoryTarget,
    reading: Weak<str>,
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        self.same_inspection(other) && self.reading.ptr_eq(&other.reading)
    }
}

impl Source {
    pub(in crate::app) fn same_inspection(&self, other: &Self) -> bool {
        self.origin == other.origin
            && self.visit.ptr_eq(&other.visit)
            && self.target == other.target
    }

    pub(in crate::app) fn live(&self, pane: u64, generation: u64) -> bool {
        (self.origin.pane, self.origin.connection) == (pane, generation)
            && self.visit.upgrade().is_some()
            && self.reading.upgrade().is_some()
    }

    pub(in crate::app) fn task(&self) -> Task {
        match self.target {
            InventoryTarget::Service(_) => Task::ServiceSnapshot,
            InventoryTarget::Container(_) => Task::ContainerSnapshot,
        }
    }

    pub(super) fn activate(
        &self,
        app: &mut TerminalApp,
        route: Route,
        new: bool,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let Some(origin) = app.inspection_checks_origin() else {
            return;
        };
        let Some(current) = app
            .health
            .inventory
            .as_ref()
            .filter(|b| !b.pending() && b.action_review.is_none() && b.selected.is_none())
            .and_then(|b| b.inspection.as_ref())
            .and_then(|i| i.snapshot_source(origin))
        else {
            return;
        };
        if *self == current
            && app.can_start_analysis()
            && app.snapshot_route(self) == route
            && let Some(text) = self.reading.upgrade()
        {
            app.review_health_snapshot(self, if new { Route::New } else { route }, &text, ctx);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Route {
    New,
    Resume(TabId, u64),
    FollowUp(TabId, u64, usize),
}

impl inspection::Inspection {
    fn snapshot_source(&self, origin: clipboard_paste::Origin) -> Option<Source> {
        let (target, text) = self.analysis_snapshot()?;
        Some(Source {
            origin,
            visit: Arc::downgrade(&self.visit),
            target,
            reading: Arc::downgrade(&text),
        })
    }

    pub(super) fn snapshot_button(
        &self,
        app: &TerminalApp,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some(source) = app
            .inspection_checks_origin()
            .and_then(|origin| self.snapshot_source(origin))
        else {
            return View::empty();
        };
        let route = app.snapshot_route(&source);
        let enabled = enabled && app.can_start_analysis();
        if matches!(route, Route::FollowUp(..)) {
            return View::component::<SnapshotMenu>(Input {
                source,
                route,
                enabled,
                sender: ctx.sender(),
            });
        }
        let (name, glyph, hint) = match (&source.target, route) {
            (_, Route::Resume(..)) => (
                "Return to snapshot review",
                "\u{e8a7}",
                "Reopen the draft or conversation for this reading",
            ),
            (InventoryTarget::Service(_), _) => (
                "Review service snapshot with OpenRouter…",
                "\u{e8f2}",
                "Review this snapshot · Unit name, paths and status text stay local",
            ),
            (InventoryTarget::Container(_), _) => (
                "Review container snapshot with OpenRouter…",
                "\u{e8f2}",
                "Review Docker state and limits · Pause live usage to include the last reading",
            ),
        };
        title_tools::button(name)
            .is_enabled(enabled)
            .on_click(
                ctx.callback(move |_| {
                    message(Action::ReviewSnapshot(source.clone(), route, false))
                }),
            )
            .content(FontIcon::new().glyph(glyph))
            .tooltip_with(title_tools::below(hint))
    }
}

// Background Health redraws must not dismiss the menu under the pointer.
#[derive(Clone)]
struct Input {
    source: Source,
    route: Route,
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source && self.route == other.route && self.enabled == other.enabled
    }
}

struct SnapshotMenu;

impl Component for SnapshotMenu {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        const ATTACH: &str = "Attach snapshot to follow-up";
        const NEW: &str = "Start a new snapshot review";
        let source = input.source.clone();
        let route = input.route;
        title_tools::button("Review updated snapshot")
            .is_enabled(input.enabled)
            .content(
                FontIcon::new()
                    .glyph("\u{e723}")
                    .tooltip_with(title_tools::below(
                        "Attach this reading to the conversation or start a new review",
                    )),
            )
            .menu(Menu::new(
                [MenuItem::item("attach", ATTACH), MenuItem::item("new", NEW)],
                input
                    .sender
                    .callback(move |label: String| match label.as_str() {
                        ATTACH | NEW => {
                            message(Action::ReviewSnapshot(source.clone(), route, label == NEW))
                        }
                        _ => Message::ControlIdle,
                    }),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_may_change_the_reading_but_never_the_origin_visit_or_full_id() {
        let visit = Arc::new(());
        let original: Arc<str> = "Status=running".into();
        let mut source = Source {
            origin: clipboard_paste::Origin {
                pane: 2,
                connection: 7,
                group: 1,
            },
            visit: Arc::downgrade(&visit),
            target: InventoryTarget::Container(ContainerId::parse("a".repeat(64)).unwrap()),
            reading: Arc::downgrade(&original),
        };
        let old = source.clone();
        let current: Arc<str> = "Status=running".into();
        source.reading = Arc::downgrade(&current);
        drop(original);
        assert!(old.same_inspection(&source));
        assert!(old != source);
        assert!(!old.live(2, 7));
        assert!(source.live(2, 7));
        let mut other = source.clone();
        other.origin.connection += 1;
        assert!(!source.same_inspection(&other));
        other = source.clone();
        other.visit = Arc::downgrade(&Arc::new(()));
        assert!(!source.same_inspection(&other));
        other = source.clone();
        other.target =
            InventoryTarget::Container(ContainerId::parse(format!("{}b", "a".repeat(63))).unwrap());
        assert!(!source.same_inspection(&other));
    }
}
