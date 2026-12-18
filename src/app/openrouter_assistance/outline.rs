//! Local navigation within a completed analysis, without re-parsing model text.
use super::*;

const MENU: &str = "Jump in analysis";
const TOP: &str = "Top of analysis";
const REPLY: &str = "Latest reply";
const QUESTION: &str = "Ask a follow-up";

#[derive(Default)]
pub(super) struct Anchors {
    pub(super) top: ElementRef<Grid>,
    pub(super) reply: ElementRef<Grid>,
    pub(super) question: ElementRef<TextBox>,
}

#[derive(Default)]
pub(super) struct Outline {
    ticket: Arc<()>,
    sections: file_drawer::markdown::Sections,
    menu: std::cell::OnceCell<Menu>,
}

impl Outline {
    pub(super) fn mark(&mut self, title: &str, block: View) -> View {
        self.sections.mark(title, block)
    }

    fn items(&self) -> Vec<MenuItem> {
        let mut items = vec![
            MenuItem::item("top", TOP),
            MenuItem::item("reply", REPLY),
            MenuItem::item("follow-up", QUESTION),
        ];
        self.sections.append_items(&mut items);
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
                let Some(anchor) = outline.sections.anchor(label) else {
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
