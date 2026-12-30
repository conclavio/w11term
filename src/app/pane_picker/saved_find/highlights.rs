//! Pane-only marks. The DPAPI library never persists highlight state.
use super::*;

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
    pub(super) fn highlight_bar(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let Source::Find(origin, epoch) = self.source else {
            return View::empty();
        };
        let Some(Page::Terminal(tab)) = app.tabs.active().map(|t| &t.page) else {
            return View::empty();
        };
        if self.page != PageState::Browse
            || app.paste_origin() != Some(origin)
            || !valid(tab, epoch)
        {
            return View::empty();
        }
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
        ink: Ink,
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
        let current = if tab.find.highlights.get(ink).is_some() {
            self.notice = Some(format!("Cleared {} highlights.", name(ink)));
            None
        } else if applicable(tab) {
            self.notice = Some(format!(
                "Keeping {} highlights after Find closes.",
                name(ink)
            ));
            Some(self.current.clone())
        } else {
            return;
        };
        self.version = Arc::new(());
        tab.find.highlights.change(origin.connection, ink, current);
        tab.surface.invalidator.invalidate();
        tab.find.highlights.schedule(id, tab, ctx);
    }
}
