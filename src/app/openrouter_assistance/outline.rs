//! Local navigation within a completed analysis, without re-parsing model text.
use super::*;

const MENU: &str = "Jump in analysis";
const TOP: &str = "Top of analysis";
const REPLY: &str = "Latest reply";
const QUESTION: &str = "Ask a follow-up";
const GROUP: usize = 10;
const MAX_SECTIONS: usize = 100;

#[derive(Default)]
pub(super) struct Anchors {
    pub(super) top: ElementRef<Grid>,
    pub(super) reply: ElementRef<Grid>,
    pub(super) question: ElementRef<TextBox>,
}

#[derive(Default)]
pub(super) struct Outline {
    ticket: Arc<()>,
    headings: Vec<(String, ElementRef<Grid>)>,
    menu: std::cell::OnceCell<Menu>,
}

impl Outline {
    pub(super) fn mark(&mut self, title: &str, block: View) -> View {
        if self.headings.len() == MAX_SECTIONS || title.trim().is_empty() {
            return block;
        }
        // Menu callbacks carry labels. Keep even identical or shortened titles
        // distinct, and separate untrusted headings from the three fixed actions.
        let title = approval_text_preview(title.trim(), 56);
        let label = format!("{} · {title}", self.headings.len() + 1);
        let anchor = ElementRef::default();
        let block = Grid::new().element_ref(&anchor).children((block,));
        self.headings.push((label, anchor));
        block
    }

    fn items(&self) -> Vec<MenuItem> {
        let mut items = vec![
            MenuItem::item("top", TOP),
            MenuItem::item("reply", REPLY),
            MenuItem::item("follow-up", QUESTION),
        ];
        if !self.headings.is_empty() {
            items.push(MenuItem::separator("sections"));
        }
        for (i, group) in self.headings.chunks(GROUP).enumerate() {
            let first = i * GROUP + 1;
            let entries = group
                .iter()
                .enumerate()
                .map(|(n, (label, _))| MenuItem::item(first + n, label.clone()));
            if self.headings.len() <= GROUP {
                items.extend(entries);
            } else {
                let last = first + group.len() - 1;
                items.push(MenuItem::submenu(
                    i,
                    format!("Sections {first}–{last}"),
                    entries,
                ));
            }
        }
        items
    }

    fn button(&self, id: TabId, ctx: &ViewContext<TerminalApp>, idle: bool) -> View {
        let menu = self.menu.get_or_init(|| {
            let ticket = self.ticket.clone();
            Menu::new(
                self.items(),
                ctx.callback(move |label| message(Action::Jump(id, ticket.clone(), label))),
            )
        });
        title_tools::button(MENU)
            .is_enabled(idle)
            .content(
                FontIcon::new()
                    .glyph("\u{e8fd}")
                    .tooltip_with(title_tools::below(MENU)),
            )
            .menu(menu.clone())
    }
}

impl PageState {
    fn current_outline(&self) -> Option<&Outline> {
        Some(&self.turns.last()?.formatted.get()?.outline)
    }

    pub(super) fn jump(&self, ticket: &Arc<()>, label: &str) {
        let Some(outline) = self.current_outline() else {
            return;
        };
        if !self.conversation_visible() || !Arc::ptr_eq(&outline.ticket, ticket) {
            return;
        }
        let anchor = match label {
            QUESTION => {
                let _ = self.anchors.question.request_bring_into_view();
                let _ = self.anchors.question.request_focus();
                return;
            }
            TOP => &self.anchors.top,
            REPLY => &self.anchors.reply,
            _ => {
                let Some((_, anchor)) = outline.headings.iter().find(|(title, _)| title == label)
                else {
                    return;
                };
                anchor
            }
        };
        let _ = anchor.request_bring_into_view();
    }

    pub(super) fn with_outline(
        &self,
        id: TabId,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
        body: View,
        idle: bool,
    ) -> View {
        let Some(outline) = self.current_outline() else {
            return body;
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Grid::new()
                    .margin(Thickness::new(12.0, 8.0, 12.0, 0.0))
                    .max_width(900.0)
                    .columns([GridLength::Auto, GridLength::STAR])
                    .column_spacing(6.0)
                    .children((
                        outline.button(id, ctx, idle),
                        Border::new()
                            .grid_column(1)
                            .content(self.heading(id, app, ctx)),
                    )),
                Border::new().grid_row(1).content(body),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rendered_top_level_titles_enter_the_menu_and_each_gets_a_distinct_anchor() {
        let mut outline = Outline::default();
        let text = "# Ask a follow-up\n\n## **Same** [text](https://example.org)\n\n## Same text\n\n> # Quoted\n\n~~~sh\n# Shell comment\n~~~\n\nLast\n----";
        file_drawer::markdown::Document::response_with_headings(
            text,
            &mut |_, _| None,
            &mut |title, view| outline.mark(title, view),
        )
        .unwrap();
        let names = outline
            .headings
            .iter()
            .map(|(label, _)| label.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "1 · Ask a follow-up",
                "2 · Same text",
                "3 · Same text",
                "4 · Last"
            ]
        );
        assert_ne!(outline.headings[1].1, outline.headings[2].1);
    }

    #[test]
    fn long_and_repeated_headings_are_bounded_and_grouped() {
        let mut outline = Outline::default();
        let title = "λ".repeat(1_000);
        for _ in 0..=MAX_SECTIONS {
            let _ = outline.mark(&title, View::empty());
        }
        assert_eq!(outline.headings.len(), MAX_SECTIONS);
        assert!(outline.headings.iter().all(|(s, _)| s.chars().count() < 65));
        let entries = outline.items();
        assert_eq!(entries.len(), 4 + MAX_SECTIONS / GROUP);
        assert!(
            matches!(entries.last(), Some(MenuItem::Submenu { items, .. }) if items.len() == GROUP)
        );
    }
}
