//! Pane-only marks. The DPAPI library never persists highlight state.
use super::*;
use crate::app::find_highlights::Slot;

fn name(ink: Ink) -> &'static str {
    match ink {
        Ink::Mint => "mint",
        Ink::Sky => "sky",
        Ink::Coral => "coral",
        Ink::Violet => "violet",
    }
}

fn valid(tab: &LiveTab, epoch: u64) -> bool {
    tab.find.open && tab.find.epoch == epoch && tab.find_available()
}

fn applicable(tab: &LiveTab) -> bool {
    tab.session
        .frames
        .load()
        .search
        .as_ref()
        .is_some_and(|snapshot| {
            tab.find.matches(snapshot) && !snapshot.query.is_empty() && snapshot.error.is_none()
        })
}

impl State {
    fn local_tab<'a>(&self, app: &'a TerminalApp) -> Option<(&'a LiveTab, u64)> {
        let Source::Find(origin, epoch) = self.source else {
            return None;
        };
        let Page::Terminal(tab) = &app.tabs.active()?.page else {
            return None;
        };
        (self.page == PageState::Browse && app.paste_origin() == Some(origin) && valid(tab, epoch))
            .then_some((tab, origin.connection))
    }

    pub(super) fn highlight_button(
        &self,
        app: &TerminalApp,
        entry: &Entry,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some((tab, connection)) = self.local_tab(app) else {
            return View::empty();
        };
        let slot = tab.find.highlights.slot(connection, &entry.search);
        let active = matches!(slot, Some(Slot::Assigned(_)));
        let label = if active {
            format!("Stop highlighting saved search {}", entry.name)
        } else {
            format!("Highlight saved search {}", entry.name)
        };
        let icon = TextBlock::new().font_size(20.0);
        let (icon, tip) = match slot {
            Some(Slot::Assigned(ink)) => {
                let [r, g, b] = ink.rgb();
                (
                    icon.text("●").foreground(Color::rgb(r, g, b)),
                    format!("Clear {} highlights · Ctrl+Enter", name(ink)),
                )
            }
            Some(Slot::Free(ink)) => (
                icon.text("○"),
                format!(
                    "Highlight in {} without changing Find · Ctrl+Enter",
                    name(ink)
                ),
            ),
            None => (
                icon.text("○"),
                "Clear a color first. All four are in use.".into(),
            ),
        };
        title_tools::button(&label)
            .grid_column(1)
            .is_enabled(!self.busy && slot.is_some())
            .on_click(self.choice(ctx, Choice::ToggleHighlight(entry.id)))
            .content(icon)
            .tooltip_with(title_tools::below(tip))
    }

    pub(super) fn highlight_bar(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let Some((tab, _)) = self.local_tab(app) else {
            return View::empty();
        };
        let available = applicable(tab);
        let colors = Ink::ALL.into_iter().map(|ink| {
            let [r, g, b] = ink.rgb();
            let color = name(ink);
            let query = tab.find.highlights.get(ink);
            let action = if query.is_some() { "Clear" } else { "Keep" };
            let label = format!("{action} {color} highlights");
            let tip = if let Some(q) = query {
                format!("{label}\n{}", caption(q))
            } else if available {
                format!("{label} after closing Find\n{}", caption(&self.current))
            } else {
                "Enter a valid query in Find first".into()
            };
            KeyedView::new(
                color,
                title_tools::button(&label)
                    .is_enabled(!self.busy && (query.is_some() || available))
                    .on_click(self.choice(ctx, Choice::Highlight(ink)))
                    .content(
                        TextBlock::new()
                            .font_size(20.0)
                            .foreground(Color::rgb(r, g, b))
                            .text(if query.is_some() { "×" } else { "●" }),
                    )
                    .tooltip_with(title_tools::below(tip)),
            )
        });
        let subtitle = if available {
            caption(&self.current)
        } else {
            "Enter a query in Find to add a color".into()
        };
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                StackPanel::new().children((
                    TextBlock::new()
                        .text("Keep highlighted in this pane")
                        .text_trimming(TextTrimming::CharacterEllipsis),
                    TextBlock::new()
                        .font_size(12.0)
                        .text(&subtitle)
                        .text_trimming(TextTrimming::CharacterEllipsis)
                        .tooltip_with(title_tools::below(subtitle)),
                )),
                StackPanel::new()
                    .grid_column(1)
                    .orientation(Orientation::Horizontal)
                    .keyed_children(colors),
            ))
    }

    pub(super) fn highlight(
        &mut self,
        choice: Choice,
        tab: &mut LiveTab,
        id: TabId,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let Source::Find(origin, epoch) = self.source else {
            return;
        };
        if self.page != PageState::Browse || !valid(tab, epoch) {
            return;
        }
        let (ink, search) = match choice {
            Choice::Highlight(ink) if tab.find.highlights.get(ink).is_some() => (ink, None),
            Choice::Highlight(ink) if applicable(tab) => (ink, Some(self.current.clone())),
            Choice::ToggleHighlight(key) => {
                let Some(&i) = self.visible.iter().find(|&&i| self.items[i].id == key) else {
                    return;
                };
                let saved = &self.items[i].search;
                match tab.find.highlights.slot(origin.connection, saved) {
                    Some(Slot::Assigned(ink)) => (ink, None),
                    Some(Slot::Free(ink)) => (ink, Some(saved.clone())),
                    None => {
                        self.notice = Some("Clear a color first. All four are in use.".into());
                        return;
                    }
                }
            }
            _ => return,
        };
        if search.is_none() {
            self.notice = Some(format!("Cleared {} highlights.", name(ink)));
        } else {
            self.notice = Some(format!(
                "Keeping {} highlights after Find closes.",
                name(ink)
            ));
        }
        self.version = Arc::new(());
        tab.find.highlights.change(origin.connection, ink, search);
        tab.surface.invalidator.invalidate();
        tab.find.highlights.schedule(id, tab, ctx);
    }
}
