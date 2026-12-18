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
    reveal: Option<PendingJump>,
}

struct PendingJump {
    token: Arc<()>,
    target: ElementRef<Grid>,
}

#[derive(Default)]
pub(super) struct Outline {
    ticket: Arc<()>,
    pub(super) earlier: ElementRef<Grid>,
    sections: file_drawer::markdown::Sections,
    menu: std::cell::OnceCell<Menu>,
}

impl Outline {
    pub(super) fn mark(&mut self, title: &str, block: View) -> View {
        self.sections.mark(title, block)
    }

    fn items(&self, earlier: &[Turn]) -> Vec<MenuItem> {
        let mut items = vec![
            MenuItem::item("top", TOP),
            MenuItem::item("reply", REPLY),
            MenuItem::item("follow-up", QUESTION),
        ];
        if !earlier.is_empty() {
            items.push(MenuItem::submenu(
                "earlier",
                "Earlier replies",
                earlier
                    .iter()
                    .enumerate()
                    .map(|(i, turn)| MenuItem::item(i, earlier_label(i, turn))),
            ));
        }
        self.sections.append_items(&mut items);
        items
    }

    fn button(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
        earlier: &[Turn],
    ) -> View {
        let menu = self.menu.get_or_init(|| {
            let ticket = self.ticket.clone();
            Menu::new(
                self.items(earlier),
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

fn earlier_label(index: usize, turn: &Turn) -> String {
    let label = format!("Reply {}", index + 1);
    let question = turn.question.trim();
    if question.is_empty() {
        label
    } else {
        format!("{label} · {}", approval_text_preview(question, 48))
    }
}

impl PageState {
    fn current_outline(&self) -> Option<&Outline> {
        Some(&self.turns.last()?.formatted.get()?.outline)
    }

    pub(super) fn jump(&mut self, ticket: &Arc<()>, label: &str) -> Option<Arc<()>> {
        if !self.conversation_visible() || !Arc::ptr_eq(&self.current_outline()?.ticket, ticket) {
            return None;
        }
        let opening = self.anchors.reveal.take().is_some();
        if label.starts_with("Reply ") {
            let (_, turn) = self.turns[..self.turns.len() - 1]
                .iter()
                .enumerate()
                .find(|(i, turn)| earlier_label(*i, turn) == label)?;
            let target = turn.formatted.get()?.outline.earlier.clone();
            if self.expanded.insert(Section::Earlier) || opening {
                let token = Arc::new(());
                self.anchors.reveal = Some(PendingJump {
                    token: token.clone(),
                    target,
                });
                return Some(token);
            }
            let _ = target.request_bring_into_view();
            return None;
        }
        let anchor = match label {
            QUESTION => {
                let _ = self.anchors.question.request_bring_into_view();
                let _ = self.anchors.question.request_focus();
                return None;
            }
            TOP => &self.anchors.top,
            REPLY => &self.anchors.reply,
            _ => self.current_outline()?.sections.anchor(label)?,
        };
        let _ = anchor.request_bring_into_view();
        None
    }

    pub(super) fn reveal_earlier(&mut self, ticket: &Arc<()>, token: &Arc<()>) {
        if let Some(pending) = self
            .anchors
            .reveal
            .take_if(|p| Arc::ptr_eq(&p.token, token))
            && self.conversation_visible()
            && self.expanded.contains(&Section::Earlier)
            && self
                .current_outline()
                .is_some_and(|outline| Arc::ptr_eq(ticket, &outline.ticket))
        {
            let _ = pending.target.request_bring_into_view();
        }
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
                        outline.button(id, ctx, idle, &self.turns[..self.turns.len() - 1]),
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

    fn completed(question: &str) -> Turn {
        Turn {
            question: question.into(),
            reply: Reply {
                text: "answer".into(),
                model: None,
                truncated: false,
                usage: None,
            },
            output: None,
            attachment: None,
            formatted: Formatted {
                view: View::empty(),
                outline: Outline::default(),
                snippets: vec![],
                checks: vec![],
                commands: vec![],
            }
            .into(),
        }
    }

    #[test]
    fn earlier_reply_navigation_is_bounded_and_tied_to_the_current_answer() {
        let mut page = PageState::default();
        page.question = "draft".into();
        page.turns = vec![completed(""), completed("why?"), completed("why?")];
        let ticket = page.current_outline().unwrap().ticket.clone();
        let first = &page.turns[0];
        assert_eq!(earlier_label(0, first), "Reply 1");
        let bad = completed(&"雪\r\n\u{1b}".repeat(100));
        let label = earlier_label(1, &bad);
        assert!(!label.chars().any(char::is_control));
        assert!(label.chars().count() < 128);
        page.jump(&Arc::new(()), "Reply 2 · why?");
        page.jump(&ticket, "Reply 3 · why?");
        page.jump(&ticket, "Reply 2 · stale");
        assert!(!page.expanded.contains(&Section::Earlier));
        let stale = page.jump(&ticket, "Reply 1").unwrap();
        let latest = page.jump(&ticket, "Reply 2 · why?").unwrap();
        page.reveal_earlier(&ticket, &stale);
        assert!(page.expanded.contains(&Section::Earlier));
        let pending = page.anchors.reveal.as_ref().unwrap();
        assert_eq!(
            pending.target,
            page.turns[1].formatted.get().unwrap().outline.earlier
        );
        assert!(Arc::ptr_eq(&latest, &pending.token));
        page.jump(&ticket, TOP);
        assert!(page.anchors.reveal.is_none());
        assert_eq!(page.question, "draft");
    }
}
