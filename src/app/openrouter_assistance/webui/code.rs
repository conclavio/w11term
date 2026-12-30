//! Keep code actions tied to the assistant blocks actually rendered by Markdown.
//! Quoting stages plain text for review, independently of checked messages.
use super::*;

pub(super) struct Rendered {
    ticket: Arc<()>,
    idle: bool,
    snippets: Vec<Arc<str>>,
    view: View,
}

#[derive(Clone)]
pub struct Block {
    reader: Arc<()>,
    index: usize,
    number: usize,
    snippet: Arc<str>,
}

pub(super) struct Prompt {
    ticket: Arc<()>,
    block: Block,
    sequence: u64,
    target: Option<&'static str>,
}

#[derive(Clone)]
pub enum Edit {
    Copy(Block),
    Quote(Block),
    Cancel(Arc<()>),
    Draft(Arc<()>),
    Attach(Arc<()>),
}

impl Reader {
    pub(super) fn render_message(
        &self,
        index: usize,
        idle: bool,
        mut tools: impl FnMut(Block) -> View,
    ) -> View {
        let item = &self.messages[index];
        let mut cached = item.rendered.borrow_mut();
        if let Some(current) = cached.as_ref()
            && Arc::ptr_eq(&current.ticket, &self.ticket)
            && current.idle == idle
        {
            return current.view.clone();
        }

        let mut snippets = Vec::new();
        let markdown = if item.user {
            None
        } else {
            file_drawer::markdown::Document::response(&item.text, &mut |code, _| {
                let snippet = Arc::<str>::from(code);
                let number = snippets.len();
                snippets.push(snippet.clone());
                Some(tools(Block {
                    reader: self.ticket.clone(),
                    index,
                    number,
                    snippet,
                }))
            })
        };
        let view = markdown.unwrap_or_else(|| selectable_text(&item.text, ""));
        *cached = Some(Rendered {
            ticket: self.ticket.clone(),
            idle,
            snippets,
            view: view.clone(),
        });
        view
    }

    fn displays(&self, block: &Block) -> bool {
        if !Arc::ptr_eq(&self.ticket, &block.reader)
            || self.choosing()
            || self.review_page.is_some()
            || !self.visible().contains(&block.index)
        {
            return false;
        }
        let item = &self.messages[block.index];
        !item.user
            && item.rendered.borrow().as_ref().is_some_and(|rendered| {
                rendered.idle
                    && Arc::ptr_eq(&rendered.ticket, &self.ticket)
                    && rendered
                        .snippets
                        .get(block.number)
                        .is_some_and(|s| Arc::ptr_eq(s, &block.snippet))
            })
    }

    pub(super) fn cancel_code(&mut self) {
        self.code = None;
        self.ticket = Arc::new(());
    }
}

impl PageState {
    pub(super) fn code_action(&mut self, edit: Edit) {
        if self.pending.is_some() {
            return;
        }
        let target = self.quote_target();
        let Some(web) = self.web.as_deref_mut() else {
            return;
        };
        if web.edit.is_some()
            || web.confirm
            || web
                .location
                .as_ref()
                .is_some_and(refresh::Location::confirming)
        {
            return;
        }
        let Some(reader) = &mut web.reader else {
            return;
        };
        if let Some(prompt) = &reader.code {
            let (ticket, attach) = match edit {
                Edit::Cancel(ticket) if Arc::ptr_eq(&ticket, &prompt.ticket) => {
                    reader.cancel_code();
                    return;
                }
                Edit::Attach(ticket) => (ticket, true),
                Edit::Draft(ticket) => (ticket, false),
                _ => return,
            };
            if !Arc::ptr_eq(&ticket, &prompt.ticket)
                || prompt.sequence != self.sequence
                || !prompt.block.fits(self.input_limit)
                || !reader.displays(&prompt.block)
                || (attach && (target.is_none() || target != prompt.target))
            {
                return;
            }
            let text = prompt.block.snippet.to_string();
            if attach {
                self.stage_excerpt(Attachment::WebChat { web_chat: text });
            } else {
                self.start_quoted_analysis(text);
            }
            return;
        }
        match edit {
            Edit::Copy(block) if reader.displays(&block) => {
                self.status = Some(match w11term::clipboard::write(&block.snippet) {
                    Ok(()) => "Copied code to the clipboard.".into(),
                    Err(_) => "Could not copy code to the clipboard.".into(),
                });
            }
            Edit::Quote(block) if block.fits(self.input_limit) && reader.displays(&block) => {
                self.review = None;
                reader.code = Some(Prompt {
                    ticket: Arc::new(()),
                    block,
                    sequence: self.sequence,
                    target,
                });
            }
            _ => {}
        }
    }
}

impl Block {
    fn fits(&self, limit: InputLimit) -> bool {
        self.snippet.len() <= limit.bytes()
    }

    pub(super) fn buttons(
        self,
        id: TabId,
        idle: bool,
        limit: InputLimit,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let copy = self.clone();
        let fits = self.fits(limit);
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(6.0)
            .children((
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .is_enabled(idle)
                    .on_click(
                        ctx.callback(move |_| event(id, Action::Code(Edit::Copy(copy.clone())))),
                    )
                    .content("Copy code"),
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .is_enabled(idle && fits)
                    .on_click(
                        ctx.callback(move |_| event(id, Action::Code(Edit::Quote(self.clone())))),
                    )
                    .content(if fits {
                        "Quote this block".to_owned()
                    } else {
                        format!("Over {}", limit.label())
                    }),
            ))
    }
}

impl Prompt {
    pub(super) fn view(&self, id: TabId, ctx: &ViewContext<TerminalApp>) -> View {
        let button = |label: &str, action: fn(Arc<()>) -> Edit| {
            let ticket = self.ticket.clone();
            Button::new()
                .on_click(ctx.callback(move |_| event(id, Action::Code(action(ticket.clone())))))
                .content(label)
        };
        ScrollViewer::new().content(
            StackPanel::new()
                .max_width(760.0)
                .margin(16.0)
                .spacing(10.0)
                .children((
                    TextBlock::new()
                        .font_size(22.0)
                        .text(format!(
                            "Quote block {} · Message {}",
                            self.block.number + 1,
                            self.block.index + 1
                        )),
                    view::label("Only this block will be added as editable text. Review it and your question before sending."),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            if let Some(target) = self.target {
                                button(&format!("Attach to {target}"), Edit::Attach)
                            } else {
                                View::empty()
                            },
                            button("Draft with this block", Edit::Draft),
                            button("Cancel", Edit::Cancel),
                        )),
                    selectable_text(&self.block.snippet, ""),
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reader() -> Reader {
        Reader::new(
            "Conversation".into(),
            Chat {
                messages: vec![
                    api::Message {
                        user: true,
                        text: "Hidden question\n\n    no user action".into(),
                    },
                    api::Message {
                        user: false,
                        text: "Before\r\n~~~sh\r\necho 雪\r\n  next\r\n~~~\r\nAfter\n\n    second"
                            .into(),
                    },
                ],
                omitted: false,
            },
        )
    }

    fn blocks(reader: &Reader, index: usize) -> Vec<Block> {
        let mut blocks = vec![];
        let _ = reader.render_message(index, true, |block| {
            blocks.push(block);
            View::empty()
        });
        blocks
    }

    fn page(reader: Reader) -> PageState {
        let mut page = PageState::default();
        page.web = Some(Box::new(Panel {
            reader: Some(reader),
            ..Default::default()
        }));
        page
    }

    fn current(page: &PageState) -> &Reader {
        page.web.as_ref().unwrap().reader.as_ref().unwrap()
    }

    fn prompt(page: &PageState) -> Arc<()> {
        current(page).code.as_ref().unwrap().ticket.clone()
    }

    #[test]
    fn controls_are_bound_to_the_visible_message_reader_and_exact_rendered_block() {
        let mut chat = reader();
        assert!(blocks(&chat, 0).is_empty());
        let snippets = blocks(&chat, 1);
        assert_eq!(snippets.len(), 2);
        let first = &snippets[0];
        assert_eq!(&*first.snippet, "echo 雪\n  next");
        assert_eq!(&*snippets[1].snippet, "second");
        assert!(chat.displays(first));
        assert!(!chat.displays(&Block {
            number: 1,
            ..first.clone()
        }));
        assert!(!chat.displays(&Block {
            snippet: "other".into(),
            ..first.clone()
        }));
        let other = reader();
        let _ = blocks(&other, 1);
        assert!(!other.displays(first));
        chat.find_message(find::Edit::Text("Hidden question".into()));
        assert!(!chat.displays(first));
        chat.find_message(find::Edit::Text(String::new()));
        assert!(chat.displays(&blocks(&chat, 1)[0]));
        assert!(!chat.displays(first));
    }

    #[test]
    fn cancel_keeps_checked_excerpts_and_search_and_retires_both_sets_of_buttons() {
        let mut chat = reader();
        chat.messages[0].quote = Quote::Excerpt("keep this".into());
        chat.find_message(find::Edit::Text("After".into()));
        let old = chat.quoted(InputLimit::default()).unwrap();
        let first = blocks(&chat, 1).remove(0);
        let mut page = page(chat);
        page.code_action(Edit::Quote(first.clone()));
        let ticket = prompt(&page);
        page.code_action(Edit::Cancel(ticket.clone()));
        assert_eq!(current(&page).quoted(page.input_limit).unwrap(), old);
        assert_eq!(current(&page).visible(), 1..2);
        page.code_action(Edit::Quote(first));
        assert!(current(&page).code.is_none());
        let second = blocks(current(&page), 1).remove(1);
        page.code_action(Edit::Quote(second));
        page.code_action(Edit::Draft(ticket));
        assert!(current(&page).code.is_some());
        page.code_action(Edit::Draft(prompt(&page)));
        assert!(page.web.is_none() && page.review.is_none() && page.pending.is_none());
        assert!(matches!(page.task, Some(Task::WebChat)));
        assert_eq!(page.evidence, "second");
    }

    #[test]
    fn attach_rechecks_slot_and_stages_only_the_chosen_code_for_review() {
        let chat = reader();
        let first = blocks(&chat, 1).remove(0);
        let mut page = page(chat);
        page.task = Some(Task::Viewport);
        page.evidence = "current pane".into();
        page.question = "Explain this".into();
        page.code_action(Edit::Quote(first));
        let ticket = prompt(&page);
        page.attachment = Some(Attachment::Command("busy".into()));
        page.code_action(Edit::Attach(ticket.clone()));
        assert_eq!(page.attachment.as_deref(), Some("busy"));
        page.attachment = None;
        page.code_action(Edit::Attach(ticket));
        assert_eq!(page.attachment.as_deref(), Some("echo 雪\r  next"));
        assert!(page.web.is_none() && page.review.is_none() && page.pending.is_none());
        assert_eq!(page.evidence, "current pane");
        assert_eq!(page.question, "Explain this");
    }

    #[test]
    fn follow_up_preserves_the_question_and_rejects_a_retired_conversation() {
        let chat = reader();
        let first = blocks(&chat, 1).remove(0);
        let mut page = page(chat);
        page.question = "Compare these".into();
        page.turns.push(Turn {
            output: None,
            question: "Earlier".into(),
            attachment: None,
            reply: Reply {
                text: "Reply".into(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        });
        page.code_action(Edit::Quote(first));
        let stale = prompt(&page);
        page.sequence += 1;
        page.code_action(Edit::Attach(stale.clone()));
        assert!(page.attachment.is_none());
        page.code_action(Edit::Cancel(stale));
        let second = blocks(current(&page), 1).remove(1);
        page.code_action(Edit::Quote(second));
        page.code_action(Edit::Attach(prompt(&page)));
        assert_eq!(page.attachment.as_deref(), Some("second"));
        assert_eq!(page.question, "Compare these");
        assert_eq!(page.turns.len(), 1);
        assert!(page.web.is_none() && page.review.is_none() && page.pending.is_none());
    }

    #[test]
    fn code_quote_rechecks_the_current_limit_and_carries_it_into_the_draft() {
        let mut chat = reader();
        let code = "α".repeat(openrouter::MAX_INPUT / 2 + 1);
        chat.messages[1].text = format!("    {code}");
        let old = blocks(&chat, 1).remove(0);
        let mut page = page(chat);
        page.input_limit = InputLimit::CHOICES[0];
        page.code_action(Edit::Quote(old.clone()));
        assert!(current(&page).code.is_none());

        let large = InputLimit::CHOICES[3];
        page.input_limit = large;
        page.web.as_mut().unwrap().changed_limit();
        page.code_action(Edit::Quote(old));
        assert!(current(&page).code.is_none());
        let fresh = blocks(current(&page), 1).remove(0);
        page.code_action(Edit::Quote(fresh));
        let ticket = prompt(&page);
        page.input_limit = InputLimit::default();
        page.code_action(Edit::Draft(ticket.clone()));
        assert!(current(&page).code.is_some());
        page.input_limit = large;
        page.code_action(Edit::Draft(ticket));
        assert_eq!(page.evidence, code);
        assert_eq!(page.input_limit, large);
        assert!(page.pending.is_none() && page.review.is_none());
    }

    #[test]
    fn oversized_code_keeps_copy_available_without_a_truncated_quote() {
        let mut chat = reader();
        chat.messages[1].text = format!("    {}", "a".repeat(openrouter::MAX_INPUT + 1));
        let block = blocks(&chat, 1).remove(0);
        assert!(chat.displays(&block));
        let mut page = page(chat);
        page.code_action(Edit::Quote(block));
        assert!(current(&page).code.is_none());
    }
}
