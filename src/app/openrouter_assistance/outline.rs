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
    pub(super) matched: Option<find::ReplyJump>,
    pub(super) question: ElementRef<TextBox>,
    reveal: Option<PendingJump>,
}

enum JumpOwner {
    Menu(Arc<()>),
    Search(u64),
}

struct PendingJump {
    owner: JumpOwner,
    token: Arc<()>,
    target: ElementRef<Grid>,
}

#[derive(Default)]
pub(super) struct Outline {
    pub(super) ticket: Arc<()>,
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

    pub(super) fn jump(&mut self, ticket: &Arc<()>, label: &str) {
        if !self.conversation_visible()
            || !self
                .current_outline()
                .is_some_and(|outline| Arc::ptr_eq(&outline.ticket, ticket))
        {
            return;
        }
        if label.starts_with("Reply ") {
            let Some((_, turn)) = self.turns[..self.turns.len() - 1]
                .iter()
                .enumerate()
                .find(|(i, turn)| earlier_label(*i, turn) == label)
            else {
                return;
            };
            let Some(answer) = turn.formatted.get() else {
                return;
            };
            let target = answer.outline.earlier.clone();
            if self.expanded.insert(Section::Earlier) || self.anchors.reveal.is_some() {
                self.queue_earlier_jump(JumpOwner::Menu(ticket.clone()), target);
            } else {
                let _ = target.request_bring_into_view();
            }
            return;
        }
        self.cancel_earlier_jump();
        let anchor = match label {
            QUESTION => {
                let _ = self.anchors.question.request_bring_into_view();
                let _ = self.anchors.question.request_focus();
                return;
            }
            TOP => Some(&self.anchors.top),
            REPLY => Some(&self.anchors.reply),
            _ => self
                .current_outline()
                .and_then(|outline| outline.sections.anchor(label)),
        };
        if let Some(anchor) = anchor {
            let _ = anchor.request_bring_into_view();
        }
    }

    pub(super) fn queue_earlier_match(&mut self, target: ElementRef<Grid>) {
        self.expanded.insert(Section::Earlier);
        self.queue_earlier_jump(JumpOwner::Search(self.sequence), target);
    }

    fn queue_earlier_jump(&mut self, owner: JumpOwner, target: ElementRef<Grid>) {
        self.anchors.reveal = Some(PendingJump {
            owner,
            token: Arc::new(()),
            target,
        });
    }

    pub(super) fn cancel_earlier_jump(&mut self) {
        self.anchors.reveal = None;
    }

    fn pending_earlier_jump(&self) -> Option<&PendingJump> {
        let jump = self.anchors.reveal.as_ref()?;
        let current = match &jump.owner {
            JumpOwner::Menu(ticket) => Arc::ptr_eq(&self.current_outline()?.ticket, ticket),
            JumpOwner::Search(sequence) => *sequence == self.sequence,
        };
        (current && self.conversation_visible() && self.expanded.contains(&Section::Earlier))
            .then_some(jump)
    }

    pub(super) fn schedule_earlier_jump(&self, id: TabId, ctx: &mut ViewContext<TerminalApp>) {
        let (Some(jump), Some(outline)) = (self.pending_earlier_jump(), self.current_outline())
        else {
            return;
        };
        // Building a long history can outlast the entire animation delay.
        // Start it only once Reactor publishes the expanded list. The UI
        // timer is released if navigation replaces or hides this view.
        let sender = ctx.sender();
        let token = jump.token.clone();
        let ticket = outline.ticket.clone();
        ctx.use_effect("reveal earlier reply", Arc::as_ptr(&token), move || {
            const EXPAND_MS: u32 = 350;
            let notify = move || {
                let _ = sender.send(message(Action::RevealEarlier(
                    id,
                    ticket.clone(),
                    token.clone(),
                )));
            };
            let mut fire = Some(notify.clone());
            match crate::ui_timer::RetryTimer::with_next_delay(EXPAND_MS, move || {
                if let Some(fire) = fire.take() {
                    fire();
                }
                EXPAND_MS
            }) {
                Ok(timer) => Some(Box::new(move || drop(timer))),
                Err(_) => {
                    notify();
                    None
                }
            }
        });
    }

    pub(super) fn reveal_earlier(&mut self, ticket: &Arc<()>, token: &Arc<()>) {
        if let Some(jump) = self.pending_earlier_jump()
            && Arc::ptr_eq(&jump.token, token)
            && self
                .current_outline()
                .is_some_and(|outline| Arc::ptr_eq(&outline.ticket, ticket))
        {
            let _ = jump.target.request_bring_into_view();
            self.cancel_earlier_jump();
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
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .children((
                                self.back_to_search_button(id, ctx),
                                outline.button(id, ctx, idle, &self.turns[..self.turns.len() - 1]),
                            )),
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
        page.jump(&ticket, "Reply 1");
        let stale = page.pending_earlier_jump().unwrap().token.clone();
        page.jump(&ticket, "Reply 2 · why?");
        let latest = page.pending_earlier_jump().unwrap().token.clone();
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

    #[test]
    fn history_matches_wait_for_expansion_and_obey_newer_navigation() {
        let mut page = PageState::default();
        page.turns = vec![completed(""), completed("newest")];
        let ticket = page.current_outline().unwrap().ticket.clone();
        let anchor = ElementRef::default();
        page.queue_earlier_match(anchor.clone());
        assert_eq!(page.pending_earlier_jump().unwrap().target, anchor);
        page.jump(&ticket, TOP);
        assert!(page.pending_earlier_jump().is_none());
        page.queue_earlier_match(anchor);
        page.sequence += 1;
        assert!(page.pending_earlier_jump().is_none());
    }

    #[test]
    fn collapse_and_replacement_retire_an_earlier_reply_jump() {
        let mut page = PageState::default();
        page.turns = vec![completed(""), completed("newest")];
        let ticket = page.current_outline().unwrap().ticket.clone();
        page.jump(&ticket, "Reply 1");
        let first = page.pending_earlier_jump().unwrap().token.clone();
        page.expanded.remove(&Section::Earlier);
        assert!(page.pending_earlier_jump().is_none());
        page.cancel_earlier_jump();
        page.jump(&ticket, "Reply 1");
        let second = page.pending_earlier_jump().unwrap().token.clone();
        page.reveal_earlier(&ticket, &first);
        page.reveal_earlier(&Arc::new(()), &second);
        assert!(page.pending_earlier_jump().is_some());
        page.turns.push(completed("replacement"));
        assert!(page.pending_earlier_jump().is_none());
        page.reveal_earlier(&ticket, &second);
        assert!(page.pending_earlier_jump().is_none());
    }
}
