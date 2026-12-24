//! Review the last completed question again without including the first answer
//! or consuming any work in the follow-up editor.
use super::*;

pub enum Action {
    Open(u64, usize),
    Model(Arc<()>, String),
    Review(Arc<()>),
    Send(Arc<()>),
    Close(Arc<()>),
    Choose(Arc<()>, bool),
}

pub(super) struct Panel {
    pub(super) ticket: Arc<()>,
    pub(super) picker: Option<ModelPicker>,
    approval: Option<Arc<()>>,
    pub(super) model: String,
    pub(super) second: Option<Reply>,
}

fn event(id: TabId, action: Action) -> Message {
    message(super::Action::Opinion(id, action))
}

pub(super) fn response_label(reply: &Reply) -> String {
    if reply.usage.as_ref().is_some_and(|usage| {
        usage.provider == Some(openrouter::ledger::Provider::OpenAI) && usage.returned_model_differs
    }) && let Some(model) = &reply.model
    {
        return format!(
            "Requested {} · OpenAI returned a different model ID",
            approval_text_preview(model, 96)
        );
    }
    reply.model.as_deref().map_or_else(
        || "Model response".into(),
        |model| format!("Response from {}", approval_text_preview(model, 96)),
    )
}

impl PageState {
    pub(super) fn reply_heading(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        reply: &Reply,
        idle: bool,
        save: View,
    ) -> View {
        let sequence = self.sequence;
        let count = self.turns.len();
        let label = "Get a second opinion";
        Grid::new()
            .element_ref(&self.anchors.reply)
            .columns([
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .column_spacing(8.0)
            .children((
                TextBlock::new()
                    .text(response_label(reply))
                    .vertical_alignment(VerticalAlignment::Center)
                    .text_wrapping(TextWrapping::Wrap),
                self.find_button(id, ctx, idle),
                title_tools::button(label)
                    .grid_column(2)
                    .is_enabled(idle && self.can_submit())
                    .on_click(ctx.callback(move |_| event(id, Action::Open(sequence, count))))
                    .content(
                        FontIcon::new()
                            .glyph("\u{e8ab}")
                            .tooltip_with(title_tools::below(label)),
                    ),
                Border::new().grid_column(3).content(save),
            ))
    }

    // Only the button for this exact review can dispatch a request. Other
    // actions return false, including queued clicks from a previous panel.
    pub(super) fn opinion_action(&mut self, action: Action) -> bool {
        if let Action::Open(sequence, count) = action {
            if self.opinion.is_none()
                && self.can_submit()
                && self.sequence == sequence
                && count > 0
                && count == self.turns.len()
            {
                self.review = None;
                self.status = None;
                self.interrupted_reply = None;
                self.opinion = Some(Box::new(Panel {
                    ticket: Arc::new(()),
                    picker: self
                        .selected_picker()
                        .as_ref()
                        .map(|p| ModelPicker::from_catalog(p.catalog.clone())),
                    approval: None,
                    model: self.selected_model().to_owned(),
                    second: None,
                }));
            }
            return false;
        }
        let can_submit = self.can_submit();
        let server = self.server().cloned();
        let Some(panel) = &mut self.opinion else {
            return false;
        };
        match action {
            Action::Choose(ticket, use_second) if Arc::ptr_eq(&ticket, &panel.ticket) => {
                if let Some(second) = panel.second.take() {
                    self.keep_turns(|_| true);
                    let target = if use_second {
                        &mut self.turns
                    } else {
                        self.created_chat = self.recent[0].created_chat.take();
                        &mut self.recent[0].turns
                    };
                    target.last_mut().unwrap().reply = second;
                    self.status = Some("The other answer is in Recent analyses. Your follow-up model is unchanged.".into());
                }
            }
            _ if panel.second.is_some() => (),
            Action::Close(ticket) if Arc::ptr_eq(&ticket, &panel.ticket) => {
                self.opinion = None;
                self.interrupted_reply = None;
                self.status = None;
                self.review = None;
            }
            Action::Model(ticket, model)
                if Arc::ptr_eq(&ticket, &panel.ticket) && model != panel.model =>
            {
                panel.model = model;
                panel.approval = None;
                self.review = None;
                self.status = None;
            }
            Action::Review(ticket) if Arc::ptr_eq(&ticket, &panel.ticket) => {
                let mut preferences = self.prefs.clone();
                preferences.model.clone_from(&panel.model);
                let review = Review::prepare_with_limit(
                    self.task.unwrap_or(Task::Draft),
                    preferences,
                    self.evidence.replace("\r\n", "\n").replace('\r', "\n"),
                    server,
                    self.input_limit,
                )
                .and_then(|r| {
                    r.with_reply_limit(self.reply_limit)
                        .second_opinion(self.turns.iter().map(Turn::parts))
                });
                self.review = None;
                panel.approval = None;
                match review {
                    Ok(checked) => {
                        self.status = None;
                        self.addresses = redaction::Notice::scan(&checked, true);
                        self.review = Some(checked);
                        panel.approval = Some(Arc::new(()));
                    }
                    Err(error) => self.status = Some(format!("{error:#}")),
                }
            }
            Action::Send(ticket)
                if can_submit
                    && self.review.is_some()
                    && panel
                        .approval
                        .as_ref()
                        .is_some_and(|key| Arc::ptr_eq(key, &ticket)) =>
            {
                panel.approval = None;
                return true;
            }
            _ => (),
        }
        false
    }
}

impl Panel {
    pub(super) fn reset_approval(&mut self) {
        self.ticket = Arc::new(());
        self.approval = None;
    }

    pub(super) fn receive(&mut self, reply: Reply) {
        self.second = Some(reply);
    }

    pub(super) fn send_button(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        enabled: bool,
        label: &'static str,
    ) -> View {
        let Some(key) = self.approval.clone() else {
            return View::empty();
        };
        Button::new()
            .is_enabled(enabled)
            .on_click(ctx.callback(move |_| event(id, Action::Send(key.clone()))))
            .content(label)
    }

    pub(super) fn view(&self, page: &PageState, id: TabId, ctx: &ViewContext<TerminalApp>) -> View {
        let Some(last) = page.turns.last() else {
            return View::empty();
        };
        if let Some(second) = &self.second {
            return self.compare(id, ctx, &last.reply, second);
        }
        let close = self.ticket.clone();
        let idle = page.pending.is_none();
        let edit = self.ticket.clone();
        let review = self.ticket.clone();
        let mut fields = vec![
            KeyedView::new(
                "heading",
                TextBlock::new().text("Second opinion").font_size(22.0),
            ),
            line("first", response_label(&last.reply)),
            line(
                "scope",
                "Ask the same question with the original input and earlier exchanges. The current answer and unsent draft stay out. This is a separate request and may incur a charge.",
            ),
            line("model-label", "Model for this request only"),
            KeyedView::new(
                "model",
                TextBox::new()
                    .automation_name("Second opinion model ID")
                    .is_enabled(idle)
                    .text(&self.model)
                    .placeholder_text(if page.is_direct() {
                        "OpenAI model ID"
                    } else if page.web_model.is_some() {
                        "Open WebUI model ID"
                    } else {
                        "provider/model"
                    })
                    .on_text_changed(
                        ctx.callback(move |text| event(id, Action::Model(edit.clone(), text))),
                    ),
            ),
        ];
        if let Some(server) = page.server() {
            fields.push(line(
                "provider",
                format!("{} · {}", server.provider(), server.address),
            ));
        }
        page.catalog_fields(id, ctx, &mut fields);
        fields.push(KeyedView::new(
            "reply-limit",
            page.reply_limit_control(id, ctx, idle),
        ));
        fields.push(KeyedView::new(
            "actions",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    Button::new()
                        .is_enabled(idle && !self.model.trim().is_empty())
                        .on_click(ctx.callback(move |_| event(id, Action::Review(review.clone()))))
                        .content("Review second opinion"),
                    Button::new()
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| event(id, Action::Close(close.clone()))))
                        .content("Back to analysis"),
                )),
        ));
        if !idle {
            fields.push(KeyedView::new(
                "cancel",
                panel_button(id, ctx)("Stop waiting", true, super::Action::Cancel),
            ));
        }
        page.recovery_controls(id, ctx, &mut fields);
        if let Some(status) = &page.status {
            fields.push(line("status", status));
        }
        page.review_fields(id, ctx, idle, &mut fields);
        ScrollViewer::new().content(
            StackPanel::new()
                .spacing(10.0)
                .margin(16.0)
                .max_width(880.0)
                .keyed_children(fields),
        )
    }

    fn compare(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        original: &Reply,
        second: &Reply,
    ) -> View {
        let column = |answer: &Reply, right: bool| {
            let ticket = self.ticket.clone();
            let body = read_only_answer(&answer.text);
            let label = if right {
                "Use second answer"
            } else {
                "Keep original answer"
            };
            let mut heading = response_label(answer);
            if answer.truncated {
                heading.push_str(" · Incomplete");
            }
            Grid::new()
                .grid_column(if right { 1 } else { 0 })
                .rows([GridLength::Auto, GridLength::STAR])
                .row_spacing(10.0)
                .children((
                    StackPanel::new().spacing(8.0).children((
                        Button::new()
                            .on_click(ctx.callback(move |_| {
                                event(id, Action::Choose(ticket.clone(), right))
                            }))
                            .content(label),
                        TextBlock::new()
                            .text(heading)
                            .text_wrapping(TextWrapping::Wrap)
                            .font_weight(FontWeight::SEMI_BOLD),
                        billing::usage_view(answer),
                    )),
                    ScrollViewer::new().grid_row(1).content(
                        Border::new()
                            .background(Color::rgb(35, 37, 41))
                            .padding(14.0)
                            .content(body),
                    ),
                ))
        };
        Grid::new().max_width(1560.0).margin(16.0).row_spacing(10.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new().spacing(6.0).children((
                    TextBlock::new().text("Compare answers").font_size(22.0),
                    billing::opinion_usage(original, second).map_or_else(View::empty, |text| {
                        TextBlock::new().text(text).text_wrapping(TextWrapping::Wrap).into()
                    }),
                    TextBlock::new().text("Continue with either answer. The other stays in Recent analyses. Your draft and model settings are preserved.").text_wrapping(TextWrapping::Wrap),
                )),
                Grid::new().grid_row(1).column_spacing(16.0)
                    .columns([GridLength::STAR,GridLength::STAR])
                    .children((column(original, false), column(second, true))),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(text: &str) -> Reply {
        Reply {
            text: text.into(),
            truncated: false,
            model: None,
            usage: None,
        }
    }

    #[test]
    fn different_returned_model_explains_which_id_was_priced() {
        let mut answer = reply("sample");
        answer.model = Some("OpenAI · gpt-4.1".into());
        answer.usage = Some(openrouter::Usage {
            provider: Some(openrouter::ledger::Provider::OpenAI),
            returned_model_differs: true,
            cost_usd_nanos: Some(1000),
            ..Default::default()
        });
        assert_eq!(
            response_label(&answer),
            "Requested OpenAI · gpt-4.1 · OpenAI returned a different model ID"
        );
        assert!(billing::price(&answer).contains("returned model"));
        let usage = answer.usage.as_mut().unwrap();
        usage.cost_usd_nanos = None;
        usage.estimate_issue = Some(openrouter::EstimateIssue::UnknownRate);
        assert!(billing::price(&answer).contains("returned model"));
        answer.usage.as_mut().unwrap().provider = Some(openrouter::ledger::Provider::Compatible);
        assert!(!response_label(&answer).contains("different"));
        assert!(!billing::price(&answer).contains("returned model"));
    }

    #[test]
    fn model_headings_bound_and_escape_reported_labels() {
        let mut answer = reply("answer");
        assert_eq!(response_label(&answer), "Model response");
        answer.model = Some("model\u{200b}name".into());
        assert_eq!(response_label(&answer), r"Response from model\u{200b}name");
        answer.model = Some("雪".repeat(120));
        assert_eq!(
            response_label(&answer),
            format!("Response from {}…", "雪".repeat(95))
        );
    }

    fn page() -> PageState {
        let mut page = PageState::default();
        page.saved_key = true;
        page.task = Some(Task::CommandOutput);
        page.prefs.model = "test/original".into();
        page.pane = Some((5, 6));
        page.evidence = "initial\rtext".into();
        page.question = "unsent question".into();
        page.attachment = Some(Attachment::Command("unsent capture".into()));
        page.command = Some(command::Line::Omitted(Zeroizing::new(
            "unsent command".into(),
        )));
        page.turns.push(Turn {
            output: None,
            question: "asked".into(),
            reply: reply("first answer"),
            attachment: None,
            formatted: Default::default(),
        });
        page
    }

    #[test]
    fn masking_a_second_opinion_reissues_approval_and_leaves_the_unsent_draft_behind() {
        let mut page = page();
        page.evidence = "host 192.0.2.1".into();
        page.turns[0].question = "why 192.0.2.1?".into();
        page.turns[0].reply.text = "private answer 192.0.2.1 ip-1".into();
        page.opinion_action(Action::Open(0, 1));
        let ticket = page.opinion.as_ref().unwrap().ticket.clone();
        page.opinion_action(Action::Model(ticket.clone(), "test/second".into()));
        page.opinion_action(Action::Review(ticket.clone()));
        let stale_send = page.opinion.as_ref().unwrap().approval.clone().unwrap();
        let review = page.review.as_ref().unwrap().ticket();
        page.mask_conversation(&review);
        let masked = page.opinion.as_ref().unwrap();
        assert_eq!(masked.model, "test/second");
        assert!(masked.approval.is_none() && page.review.is_none());
        assert!(page.question.is_empty() && page.attachment.is_none());
        assert_eq!(page.turns[0].reply.text, "private answer ip-2 ip-1");
        let new = masked.ticket.clone();
        page.opinion_action(Action::Review(ticket));
        assert!(page.review.is_none());
        page.opinion_action(Action::Review(new));
        assert!(!page.opinion_action(Action::Send(stale_send)));
        let messages = page
            .review
            .as_ref()
            .unwrap()
            .conversation_messages()
            .collect::<Vec<_>>();
        assert_eq!(messages, [("user", "host ip-2"), ("user", "why ip-2?")]);
        assert_eq!(page.prefs.model, "test/original");
        page.resume(page.sequence);
        assert!(page.opinion.is_none() && page.review.is_none());
        assert_eq!(page.question, "unsent question");
        assert_eq!(page.draft_text(), "unsent capture");
        assert_eq!(page.command.as_ref().unwrap().omitted(), "unsent command");
        assert_eq!(page.turns[0].reply.text, "private answer 192.0.2.1 ip-1");
    }

    #[test]
    fn changing_the_reply_limit_retires_approval_but_keeps_the_second_opinion_draft() {
        let mut page = page();
        page.opinion_action(Action::Open(0, 1));
        let ticket = page.opinion.as_ref().unwrap().ticket.clone();
        page.opinion_action(Action::Model(ticket.clone(), "test/second".into()));
        page.opinion_action(Action::Review(ticket.clone()));
        let old = page.opinion.as_ref().unwrap().approval.clone().unwrap();
        page.change_reply_limit(openrouter::ReplyLimit::CHOICES[1]);
        assert!(page.review.is_none());
        assert!(page.opinion.as_ref().unwrap().approval.is_none());
        page.opinion_action(Action::Review(ticket));
        assert!(page.review.is_none());
        let fresh = page.opinion.as_ref().unwrap().ticket.clone();
        page.opinion_action(Action::Review(fresh));
        let review = page.review.as_ref().unwrap();
        assert_eq!(review.model(), "test/second");
        assert_eq!(review.reply_limit(), openrouter::ReplyLimit::CHOICES[1]);
        assert_eq!(review.conversation_preview(), "You\nasked");
        assert!(!page.opinion_action(Action::Send(old)));
        assert_eq!(page.question, "unsent question");
        assert_eq!(page.draft_text(), "unsent capture");
    }

    #[test]
    fn only_the_active_review_can_send_and_cancellation_preserves_the_draft() {
        let mut page = page();
        page.opinion_action(Action::Open(1, 1));
        page.opinion_action(Action::Open(0, 2));
        assert!(page.opinion.is_none());
        page.opinion_action(Action::Open(0, 1));
        let ticket = page.opinion.as_ref().unwrap().ticket.clone();
        assert!(!page.bound_to(5, 6));
        page.opinion_action(Action::Review(ticket.clone()));
        let old = page.opinion.as_ref().unwrap().approval.clone().unwrap();
        assert_eq!(
            page.review.as_ref().unwrap().conversation_preview(),
            "You\nasked"
        );
        page.opinion_action(Action::Model(ticket.clone(), "test/second".into()));
        assert!(page.review.is_none());
        page.opinion_action(Action::Review(ticket.clone()));
        assert_eq!(page.review.as_ref().unwrap().model(), "test/second");
        assert!(!page.opinion_action(Action::Send(old)));
        let approved = page.opinion.as_ref().unwrap().approval.clone().unwrap();
        assert!(page.opinion_action(Action::Send(approved.clone())));
        assert!(!page.opinion_action(Action::Send(approved)));
        page.opinion_action(Action::Close(ticket.clone()));
        assert!(page.opinion.is_none() && page.review.is_none());
        assert_eq!(page.question, "unsent question");
        assert!(page.bound_to(5, 6));
        page.opinion_action(Action::Open(0, 1));
        page.opinion_action(Action::Review(ticket));
        assert!(page.review.is_none());
    }

    #[test]
    fn choosing_either_answer_archives_the_other_and_preserves_pending_work() {
        for use_second in [false, true] {
            let mut page = page();
            page.opinion_action(Action::Open(0, 1));
            let ticket = page.opinion.as_ref().unwrap().ticket.clone();
            let (job, _) = page.begin("busy", true);
            page.finish(job, Ok(Outcome::Reply(reply("second answer"))));
            assert_eq!(page.turns.len(), 1);
            page.opinion_action(Action::Choose(Arc::new(()), true));
            assert!(page.recent.is_empty());
            page.opinion_action(Action::Choose(ticket, use_second));
            assert!(page.opinion.is_none() && page.bound_to(5, 6));
            let answers = if use_second {
                ["second answer", "first answer"]
            } else {
                ["first answer", "second answer"]
            };
            assert_eq!(page.turns[0].reply.text, answers[0]);
            assert_eq!(page.recent[0].turns[0].reply.text, answers[1]);
            assert_eq!(page.recent[0].turns[0].question, "asked");
            assert_eq!(page.question, "unsent question");
            assert_eq!(page.draft_text(), "unsent capture");
            assert_eq!(page.command.as_ref().unwrap().omitted(), "unsent command");
            assert_eq!(page.prefs.model, "test/original");
            assert!(page.review.is_none());
        }
    }
}
