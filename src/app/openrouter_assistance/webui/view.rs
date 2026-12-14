use super::*;

pub(in crate::app::openrouter_assistance) fn entry(
    id: TabId,
    idle: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    Button::new()
        .style(ButtonStyle::Subtle)
        .is_enabled(idle)
        .on_click(ctx.callback(move |_| event(id, Action::Start)))
        .content("Open WebUI history…")
}

pub(super) fn label(text: &str) -> View {
    TextBlock::new()
        .font_size(12.0)
        .text(text)
        .foreground(Color::rgb(188, 192, 198))
        .text_wrapping(TextWrapping::Wrap)
        .into()
}

impl Panel {
    pub(in crate::app::openrouter_assistance) fn view(
        &self,
        id: TabId,
        page: &PageState,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let idle = page.pending.is_none();
        let button = |name: &str, action: fn() -> Action| {
            Button::new()
                .is_enabled(idle)
                .on_click(ctx.callback(move |_| event(id, action())))
                .content(name)
        };
        let mut fields = vec![KeyedView::new(
            "header",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBlock::new()
                        .text(if self.exported.is_some() {
                            "Open WebUI replies"
                        } else if self.choose_provider {
                            "Set up Open WebUI"
                        } else {
                            "Open WebUI history"
                        })
                        .font_size(22.0),
                    Button::new()
                        .grid_column(1)
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| event(id, Action::Close)))
                        .content(if matches!(page.library, library::Panel::List { .. }) {
                            "Back to saved analyses"
                        } else {
                            "Back to analysis"
                        }),
                )),
        )];
        if let Some(status) = &page.status {
            fields.push(line("status", status));
        }
        if page.pending.as_ref().is_some_and(|p| p.cancel.is_some()) {
            fields.push(KeyedView::new(
                "stop",
                Button::new()
                    .on_click(ctx.callback(move |_| event(id, Action::Stop)))
                    .content("Stop waiting"),
            ));
        }
        if let Some(chat) = &self.exported {
            fields.push(line("chat-url", chat.url()));
            if let Some(batch) = &self.replies {
                fields.push(batch.controls(id, self.reader.as_ref(), idle, ctx));
            }
            if let Some(reader) = &self.reader {
                reader.fields(&mut fields, id, idle, page.quote_target(), ctx);
            } else if idle {
                let retry = chat.clone();
                fields.push(KeyedView::new(
                    "retry",
                    Button::new()
                        .on_click(ctx.callback(move |_| event(id, Action::Check(retry.clone()))))
                        .content("Check again"),
                ));
            }
        } else if let Some(draft) = &self.edit {
            let missing = if draft.name.trim().is_empty() {
                Some("Add a connection name to continue.")
            } else if draft.address.trim().is_empty() {
                Some("Enter the server URL before entering the API key.")
            } else if draft.token.is_empty() {
                Some("Enter the API key for this server to continue.")
            } else {
                None
            };
            fields.extend([
                line("info","Use a separate Open WebUI API key with permission for the features you need. Saving protects the connection for this Windows user and makes no request."),
                KeyedView::new("connection-name",TextBox::new()
                    .automation_name("Open WebUI connection name").placeholder_text("Connection name")
                    .is_enabled(idle).text(&draft.name)
                    .on_text_changed(ctx.callback(move |s| event(id,Action::Name(s))))),
                KeyedView::new("connection-url",TextBox::new()
                    .automation_name("Open WebUI server URL").placeholder_text("https://chat.example.org")
                    .is_enabled(idle).text(&draft.address)
                    .on_text_changed(ctx.callback(move |s| event(id,Action::Address(s))))),
                KeyedView::new("key-label",label("Open WebUI API key · Changing the URL clears the key")),
                KeyedView::new("connection-key",PasswordBox::new()
                    .automation_name("Open WebUI API key").password_reveal_mode(PasswordRevealMode::Hidden)
                    .is_enabled(idle).password(draft.token.as_str())
                    .on_password_changed(ctx.callback(move |s| event(id,Action::Key(Zeroizing::new(s)))))),
                KeyedView::new("save",Button::new()
                    .is_enabled(idle && missing.is_none())
                    .on_click(ctx.callback(move |_| event(id,Action::Save)))
                    .content(if self.choose_provider { "Save and use Open WebUI" } else { "Save Open WebUI connection" })),
            ]);
            if let Some(reason) = missing {
                fields.push(KeyedView::new("required", label(reason)));
            }
            if self.server.is_some() {
                fields.push(KeyedView::new(
                    "cancel",
                    button("Cancel changes", || Action::Back),
                ));
            }
        } else if let Some(server) = &self.server {
            if self.reader.is_none() {
                fields.push(line(
                    "server",
                    format!(
                        "{} · {}",
                        approval_text_preview(&server.name, 64),
                        server.address
                    ),
                ));
            }
            if self.confirm {
                fields.push(line("confirm","Remove this connection and API key from this PC? Server chats and saved local analyses will stay in place."));
                fields.push(KeyedView::new(
                    "forget",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            button("Remove connection", || Action::Confirm),
                            button("Cancel", || Action::Back),
                        )),
                ));
            } else if let Some(reader) = &self.reader {
                if let Some(location) = &self.location {
                    location.controls(&mut fields, reader, id, idle, ctx);
                    if !location.confirming() {
                        reader.fields(&mut fields, id, idle, page.quote_target(), ctx);
                    }
                }
            } else {
                let target = server.clone();
                fields.push(KeyedView::new(
                    "tools",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .is_enabled(idle)
                                .on_click(ctx.callback(move |_| {
                                    event(id, Action::UseServer(target.clone()))
                                }))
                                .content("Use for analysis"),
                            button("Change connection…", || Action::Edit),
                            button("Forget connection…", || Action::Forget),
                        )),
                ));
                fields.push(line("hint","Use for analysis selects this server for model requests in this tab. Browsing chats leaves the model destination unchanged. Leave search empty to browse."));
                fields.push(KeyedView::new(
                    "search",
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(8.0)
                        .children((
                            TextBox::new()
                                .text(&self.query)
                                .is_enabled(idle)
                                .automation_name("Search Open WebUI chats")
                                .placeholder_text("Search server history")
                                .on_text_changed(
                                    ctx.callback(move |s| event(id, Action::Query(s))),
                                ),
                            Button::new()
                                .grid_column(1)
                                .is_enabled(idle)
                                .on_click(ctx.callback(move |_| event(id, Action::Search)))
                                .content(if self.query.trim().is_empty() {
                                    "Browse chats"
                                } else {
                                    "Search chats"
                                }),
                        )),
                ));
                if let Some(list) = &self.list {
                    list.fields(&mut fields, id, idle, ctx);
                }
            }
        }
        ScrollViewer::new().content(
            StackPanel::new()
                .max_width(760.0)
                .margin(16.0)
                .spacing(10.0)
                .keyed_children(fields),
        )
    }
}

impl List {
    fn fields(
        &self,
        fields: &mut Vec<KeyedView>,
        id: TabId,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) {
        let jump = |name: &str, to: usize, enabled: bool| {
            let ticket = self.ticket.clone();
            Button::new()
                .is_enabled(idle && enabled)
                .on_click(ctx.callback(move |_| event(id, Action::Page(ticket.clone(), to))))
                .content(name)
        };
        let title = if self.query.is_empty() {
            "Chats".into()
        } else {
            format!("Results for {}", approval_text_preview(&self.query, 80))
        };
        fields.push(KeyedView::new(
            "paging",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    jump("Previous chats", self.page - 1, self.page > 1),
                    TextBlock::new()
                        .vertical_alignment(VerticalAlignment::Center)
                        .text(format!("Page {}", self.page)),
                    jump("Next chats", self.page + 1, self.rows.len() >= 60),
                )),
        ));
        fields.push(line(
            "results",
            format!("{title} · {} on this page", self.rows.len()),
        ));
        for (index, row) in self.rows.iter().enumerate() {
            let ticket = self.ticket.clone();
            let title = if row.title.is_empty() {
                "Untitled".into()
            } else {
                approval_text_preview(&row.title, 152)
            };
            let date = row
                .updated_at
                .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
                .map(|t| {
                    t.with_timezone(&chrono::Local)
                        .format("%Y-%m-%d %H:%M %:z")
                        .to_string()
                })
                .unwrap_or_default();
            fields.push(KeyedView::new(
                format!("chat-{}", row.id),
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .is_enabled(idle)
                    .automation_name(format!("Open chat {title}"))
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Left)
                    .on_click(ctx.callback(move |_| event(id, Action::Read(ticket.clone(), index))))
                    .content(
                        StackPanel::new().spacing(3.0).children((
                            TextBlock::new()
                                .text(title)
                                .font_weight(FontWeight::SEMI_BOLD)
                                .text_wrapping(TextWrapping::Wrap),
                            label(&date),
                        )),
                    ),
            ));
        }
    }
}

impl Reader {
    fn fields(
        &self,
        fields: &mut Vec<KeyedView>,
        id: TabId,
        idle: bool,
        quote_target: Option<&'static str>,
        ctx: &ViewContext<TerminalApp>,
    ) {
        if self.branch_header(fields, id, idle, ctx) {
            return;
        }
        let (selected, bytes) = self.selection();
        fields.push(line("reader-info", if quote_target.is_some() {
            "Attach checked messages to your question or start a new draft. Your earlier conversation stays in Recent analyses. Check the selected destination before sending."
        } else {
            "Start a draft with just the checked messages. Your edits stay in Recent analyses. Review the selected destination and draft before sending."
        }));
        if self.omitted {
            fields.push(line(
                "skipped",
                "Only user and assistant text is shown. Other content was skipped.",
            ));
        }
        let ticket = self.ticket.clone();
        let attach_ticket = self.ticket.clone();
        let ready = idle && (1..=openrouter::MAX_INPUT).contains(&bytes);
        fields.push(KeyedView::new(
            "import",
            StackPanel::new().spacing(6.0).children((
                self.selection_header(id, selected, bytes, ctx),
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        if let Some(target) = quote_target {
                            Button::new()
                                .is_enabled(ready)
                                .on_click(ctx.callback(move |_| {
                                    event(id, Action::Attach(attach_ticket.clone()))
                                }))
                                .content(format!("Attach to {target}"))
                        } else {
                            View::empty()
                        },
                        Button::new()
                            .is_enabled(ready)
                            .on_click(
                                ctx.callback(move |_| event(id, Action::Import(ticket.clone()))),
                            )
                            .content("Draft with selected messages"),
                    )),
            )),
        ));
        if let Some(page) = self.review_page {
            self.selection_fields(page, id, ctx, fields);
            return;
        }
        self.find_fields(fields, id, idle, ctx);
        let visible = self.visible();
        if !self.find.active() && self.messages.len() > Reader::PER_PAGE {
            let browse = |name: &str, page: usize, enabled: bool| {
                let key = self.ticket.clone();
                Button::new()
                    .is_enabled(idle && enabled)
                    .on_click(
                        ctx.callback(move |_| event(id, Action::BrowseMessages(key.clone(), page))),
                    )
                    .content(name)
            };
            fields.push(KeyedView::new(
                "messages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        browse("Earlier messages", self.page + 1, visible.start > 0),
                        TextBlock::new()
                            .vertical_alignment(VerticalAlignment::Center)
                            .text(format!("{}–{}", visible.start + 1, visible.end)),
                        browse("Later messages", self.page.saturating_sub(1), self.page > 0),
                    )),
            ));
        }
        for index in visible {
            let item = &self.messages[index];
            let ticket = self.ticket.clone();
            let view = item.rendered.get_or_init(|| {
                if !item.user
                    && let Some(view) =
                        file_drawer::markdown::Document::response(&item.text, &mut |_, _| None)
                {
                    return view;
                }
                TextBlock::new()
                    .text(&item.text)
                    .is_text_selection_enabled(true)
                    .text_wrapping(TextWrapping::Wrap)
                    .into()
            });
            fields.push(KeyedView::new(
                format!("msg-{index}"),
                Border::new()
                    .padding(12.0)
                    .background(Color::rgb(35, 37, 41))
                    .content(
                        StackPanel::new().spacing(4.0).children((
                            CheckBox::new()
                                .is_checked(item.included())
                                .is_enabled(idle)
                                .automation_name(format!("Include chat message {}", index + 1))
                                .on_is_checked_changed(ctx.callback(move |on| {
                                    event(id, Action::Include(ticket.clone(), index, on))
                                }))
                                .content(item.caption(index)),
                            view.clone(),
                        )),
                    ),
            ));
        }
    }
}
