use super::*;
use w11term::openrouter::saved::{self, Entry, Exchange, Transcript};
use w11term::openrouter::webui::{CreatedChat, Upload};
mod preview;
mod questions;
mod search;

pub(super) enum Detail {
    Delete(u64),
    Rename {
        position: preview::Position,
        name: String,
        ticket: Arc<()>,
    },
    Read(preview::Position, std::cell::OnceCell<View>),
}

#[derive(Default)]
pub(super) enum Panel {
    #[default]
    Closed,
    Opening,
    Questions(Box<questions::Picker>),
    List {
        entries: Vec<Entry>,
        search: search::Search,
        detail: Option<Detail>,
    },
    Name(String),
    Update {
        plan: Box<saved::Continuation>,
        ticket: Arc<()>,
    },
    Export {
        upload: Box<Upload>,
        privacy: ExportPrivacy,
        ticket: Arc<()>,
    },
}

pub enum ExportPrivacy {
    Original { addresses: usize },
    Masked { original_title: String },
}

impl ExportPrivacy {
    fn edit_title(&self, upload: &Upload) -> String {
        match self {
            Self::Original { .. } => upload.title().into(),
            Self::Masked { original_title } => original_title.clone(),
        }
    }
}

pub enum Action {
    Browse,
    OpenQuestions(u64, usize),
    Questions(questions::Edit),
    Pin(Arc<()>, questions::pins::Command),
    Name,
    Title(String),
    Save,
    Append(Arc<()>),
    SaveAs,
    ReviewExport,
    MaskExport(Arc<()>),
    Create(Arc<()>),
    OpenCreated(Arc<CreatedChat>),
    DismissCreated(Arc<CreatedChat>),
    Filter(String),
    Inside(bool),
    Open(u64),
    Preview(u64),
    StartRename(preview::Position),
    EditName(Arc<()>, String),
    Rename(Arc<()>, String),
    Step(preview::Position, bool),
    Attach(preview::Position, SavedPart),
    QuoteMatch(preview::Position, Arc<()>),
    Resume(preview::Position),
    Delete(u64),
    Confirm(u64),
    Cancel,
}

pub enum Change {
    Reviewed(Box<Upload>, ExportPrivacy),
    Questions(
        Vec<questions::Row>,
        Vec<openrouter::questions::Pin>,
        Vec<String>,
    ),
    Pins(Vec<openrouter::questions::Pin>, &'static str),
    Created(Arc<CreatedChat>),
    Saved(saved::Origin),
    Offer(Box<saved::Continuation>),
    Updated(saved::Origin),
    Loaded(Vec<Entry>),
    Deleted(Vec<Entry>),
    Renamed {
        items: Vec<Entry>,
        original: saved::Origin,
        updated: saved::Origin,
        index: usize,
    },
}

pub(super) fn handoff(
    chat: &Arc<CreatedChat>,
    id: TabId,
    ctx: &ViewContext<TerminalApp>,
) -> KeyedView {
    let open = chat.clone();
    let check = chat.clone();
    let dismiss = chat.clone();
    let name = approval_text_preview(chat.server_name(), 64);
    KeyedView::new(
        "created-chat",
        Grid::new()
            .columns([
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .column_spacing(8.0)
            .children((
                StackPanel::new().spacing(3.0).children((
                    TextBlock::new()
                        .text(format!("Open WebUI snapshot · {name}"))
                        .text_wrapping(TextWrapping::Wrap),
                    TextBlock::new()
                        .text(chat.url())
                        .text_trimming(TextTrimming::CharacterEllipsis)
                        .opacity(0.75)
                        .tooltip_with(title_tools::below(chat.url())),
                )),
                Button::new()
                    .grid_column(1)
                    .automation_name("Open chat in browser")
                    .on_click(ctx.callback(move |_| event(id, Action::OpenCreated(open.clone()))))
                    .content("Open in browser"),
                Border::new().grid_column(2).content(
                    title_tools::button("Check for replies")
                        .on_click(ctx.callback(move |_| {
                            message(super::Action::WebUi(
                                id,
                                webui::Action::Check(check.clone()),
                            ))
                        }))
                        .content(FontIcon::new().glyph("\u{e72c}").tooltip_with(
                            title_tools::below("Check for replies in this Open WebUI chat"),
                        )),
                ),
                Border::new().grid_column(3).content(
                    title_tools::button("Dismiss chat link")
                        .on_click(
                            ctx.callback(move |_| {
                                event(id, Action::DismissCreated(dismiss.clone()))
                            }),
                        )
                        .content(
                            FontIcon::new()
                                .glyph("\u{e711}")
                                .tooltip_with(title_tools::below("Dismiss chat link")),
                        ),
                ),
            )),
    )
}

fn event(id: TabId, action: Action) -> Message {
    message(super::Action::Library(id, action))
}

impl PageState {
    fn quote_saved_match(&mut self, position: preview::Position, ticket: &Arc<()>) {
        let Panel::List {
            entries,
            search,
            detail: Some(Detail::Read(current, _)),
        } = &self.library
        else {
            return;
        };
        if *current != position || self.quote_target().is_none() {
            return;
        }
        let Some((_, hit)) = search.passage(position) else {
            return;
        };
        if !Arc::ptr_eq(ticket, &hit.ticket) {
            return;
        }
        let Some(body) = position
            .excerpt(entries, hit.saved)
            .and_then(|text| passage::around(text, hit.range.clone()))
        else {
            return;
        };
        self.stage_excerpt(Attachment::Saved {
            saved: hit.saved,
            excerpt: body,
        });
    }

    fn attach_saved(&mut self, position: preview::Position, saved: SavedPart) {
        let Panel::List {
            entries,
            detail: Some(Detail::Read(current, _)),
            ..
        } = &self.library
        else {
            return;
        };
        if *current != position || self.quote_target().is_none() {
            return;
        }
        if let Some(text) = position.excerpt(entries, saved) {
            self.stage_excerpt(Attachment::Saved {
                saved,
                excerpt: text.into(),
            });
        }
    }

    pub(super) fn completed(&self) -> Option<Transcript> {
        // Deliberately project only completed exchanges. The current question,
        // pending evidence, command, review and redaction undo buffer stay local.
        if self.turns.is_empty() {
            return None;
        }
        Some(Transcript {
            task: self.task?,
            evidence: self.evidence.replace("\r\n", "\n").replace('\r', "\n"),
            turns: self
                .turns
                .iter()
                .map(|turn| Exchange {
                    question: turn.question.clone(),
                    attachment: turn.attachment.clone(),
                    reply: turn.reply.clone(),
                })
                .collect(),
        })
    }

    fn restore(&mut self, entry: Entry) {
        let origin = entry.origin();
        self.open_detached(entry.transcript);
        self.fit_saved_context();
        self.saved_origin = Some(origin);
        self.status = Some(format!(
            "Opened {} · Local copy · {} input limit",
            approval_text_preview(&entry.title, 96),
            self.input_limit.label()
        ));
    }

    pub(super) fn open_detached(&mut self, transcript: Transcript) {
        self.switch_away();
        self.library = Panel::Closed;
        self.set_settings_visible(false);
        self.source_tab = None;
        self.pane = None;
        self.question.clear();
        self.task = Some(transcript.task);
        self.evidence = transcript.evidence.replace('\n', "\r");
        self.turns = transcript
            .turns
            .into_iter()
            .map(|exchange| Turn {
                output: None,
                attachment: exchange.attachment,
                question: exchange.question,
                reply: exchange.reply,
                formatted: Default::default(),
            })
            .collect();
    }

    pub(super) fn open_library(&mut self, id: TabId, ctx: &ComponentContext<TerminalApp>) {
        self.review = None;
        self.library = Panel::List {
            entries: vec![],
            search: Default::default(),
            detail: None,
        };
        let (ticket, _) = self.begin("Reading saved analyses…", false);
        run(ctx, id, ticket, move |_| {
            Ok(Outcome::Library(Change::Loaded(saved::list()?)))
        });
    }

    pub(super) fn finish_library(&mut self, change: Change) {
        match change {
            Change::Questions(rows, pins, errors) => {
                if let Panel::Questions(picker) = &mut self.library {
                    picker.loaded(rows);
                    picker.sync_pins(pins);
                    if !errors.is_empty() {
                        self.status = Some(errors.join("\n"));
                    }
                }
            }
            Change::Pins(pins, status) => {
                if let Panel::Questions(picker) = &mut self.library {
                    picker.sync_pins(pins);
                    self.status = Some(status.into());
                }
            }
            Change::Reviewed(upload, privacy) => {
                self.library = Panel::Export {
                    upload,
                    privacy,
                    ticket: Arc::new(()),
                };
            }
            Change::Created(chat) => {
                self.library = Panel::Closed;
                self.created_chat = Some(webui::Snapshot::new(chat));
            }
            Change::Offer(plan) => {
                self.library = Panel::Update {
                    plan,
                    ticket: Arc::new(()),
                };
            }
            Change::Updated(origin) => {
                self.saved_origin = Some(origin);
                self.library = Panel::Closed;
                self.status = Some("Saved analysis updated on this PC".into());
            }
            Change::Saved(origin) => {
                self.saved_origin = Some(origin);
                self.library = Panel::Closed;
                self.status = Some("Analysis saved for this Windows user".into());
            }
            Change::Loaded(entries) => {
                self.library = Panel::List {
                    entries,
                    search: Default::default(),
                    detail: None,
                }
            }
            Change::Renamed {
                items,
                original,
                updated,
                index,
            } => {
                if let Panel::List {
                    entries,
                    search,
                    detail,
                } = &mut self.library
                {
                    *entries = items;
                    search.refresh(entries);
                    *detail = Some(Detail::Read(
                        preview::Position {
                            key: updated.key(),
                            index,
                        },
                        Default::default(),
                    ));
                }
                for origin in std::iter::once(&mut self.saved_origin).chain(
                    self.recent
                        .iter_mut()
                        .map(|analysis| &mut analysis.saved_origin),
                ) {
                    if *origin == Some(original) {
                        *origin = Some(updated);
                    }
                }
                self.status = Some("Saved analysis renamed on this PC".into());
            }
            Change::Deleted(items) => {
                if let Panel::List {
                    entries,
                    detail,
                    search,
                } = &mut self.library
                {
                    *entries = items;
                    search.refresh(entries);
                    *detail = None;
                }
                self.status = Some("Saved copy deleted".into());
            }
        }
    }

    pub(super) fn library_action(
        &mut self,
        id: TabId,
        action: Action,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let visible = self.conversation_visible();
        match (&mut self.library, action) {
            (_, Action::Attach(position, part)) => self.attach_saved(position, part),
            (_, Action::QuoteMatch(position, ticket)) => self.quote_saved_match(position, &ticket),
            (Panel::Closed, Action::OpenCreated(chat)) if visible => {
                if self
                    .created_chat
                    .as_ref()
                    .is_some_and(|shown| Arc::ptr_eq(&shown.link, &chat))
                {
                    TerminalApp::open_link(chat.url());
                }
            }
            (Panel::Closed, Action::DismissCreated(chat)) if visible => {
                self.created_chat
                    .take_if(|shown| Arc::ptr_eq(&shown.link, &chat));
            }
            (Panel::Closed, Action::OpenQuestions(sequence, count)) => {
                self.open_questions(id, sequence, count, ctx)
            }
            (Panel::Questions(_), Action::Questions(edit)) => self.edit_questions(edit),
            (Panel::Questions(_), Action::Pin(key, action)) => {
                self.pin_action(id, key, action, ctx)
            }
            (Panel::Closed, Action::Browse) => self.open_library(id, ctx),
            (Panel::Closed, Action::Name) if !self.turns.is_empty() => {
                self.review = None;
                self.status = None;
                self.library = Panel::Name(String::new());
                if let Some(origin) = self
                    .saved_origin
                    .filter(|origin| origin.has_more(self.turns.len()))
                    && let Some(data) = self.completed()
                {
                    let (ticket, _) = self.begin("Checking the saved copy…", false);
                    run(ctx, id, ticket, move |_| {
                        Ok(Outcome::Library(Change::Offer(Box::new(
                            origin.review(data)?,
                        ))))
                    });
                }
            }
            (Panel::Update { ticket, .. }, Action::Append(key)) if Arc::ptr_eq(ticket, &key) => {
                let Panel::Update { plan, .. } = std::mem::take(&mut self.library) else {
                    return;
                };
                self.library = Panel::Name(String::new());
                let (ticket, _) = self.begin("Updating the saved copy…", false);
                run(ctx, id, ticket, move |_| {
                    Ok(Outcome::Library(Change::Updated(plan.commit()?)))
                });
            }
            (Panel::Update { .. }, Action::SaveAs) => {
                self.library = Panel::Name(String::new());
                self.status = None;
            }
            (Panel::Name(name), Action::Title(value)) if *name != value => {
                *name = value;
                self.status = None;
            }
            (Panel::Name(name), Action::ReviewExport) if !name.trim().is_empty() => {
                let title = name.clone();
                let Some(data) = self.completed() else { return };
                let (ticket, _) = self.begin("Preparing the chat locally…", false);
                run(ctx, id, ticket, move |_| {
                    let addresses = redaction::chat_addresses(title.trim(), &data);
                    Ok(Outcome::Library(Change::Reviewed(
                        Box::new(Upload::prepare(&title, data)?),
                        ExportPrivacy::Original { addresses },
                    )))
                });
            }
            (
                Panel::Export {
                    upload,
                    ticket,
                    privacy: ExportPrivacy::Original { addresses },
                },
                Action::MaskExport(key),
            ) if *addresses > 0 && Arc::ptr_eq(ticket, &key) => {
                let server = upload.server().clone();
                let original_title = upload.title().to_owned();
                let Some(mut data) = self.completed() else {
                    return;
                };
                // Drop the previous review and authorization before doing work.
                // Back or a failed transformation returns to the local name editor.
                self.library = Panel::Name(original_title.clone());
                let (ticket, _) = self.begin("Masking chat IPs locally…", false);
                run(ctx, id, ticket, move |_| {
                    let mut title = original_title.clone();
                    redaction::mask_chat(&mut title, &mut data)?;
                    let masked = Upload::prepare(&title, data)?;
                    anyhow::ensure!(
                        masked.server() == &server,
                        "The Open WebUI connection changed. Review the destination again."
                    );
                    Ok(Outcome::Library(Change::Reviewed(
                        Box::new(masked),
                        ExportPrivacy::Masked { original_title },
                    )))
                });
            }
            (Panel::Export { ticket, .. }, Action::Create(key)) if Arc::ptr_eq(ticket, &key) => {
                // Consume the review before dispatch. After a transport failure
                // the server may already have created the chat.
                let Panel::Export {
                    upload, privacy, ..
                } = std::mem::take(&mut self.library)
                else {
                    return;
                };
                self.library = Panel::Name(privacy.edit_title(&upload));
                let (ticket, _) = self.begin("Creating a new Open WebUI chat…", false);
                run(ctx, id, ticket, move |stopped| {
                    let chat = upload.submit(stopped)?;
                    Ok(Outcome::Library(Change::Created(Arc::new(chat))))
                });
            }
            (
                Panel::Export {
                    upload, privacy, ..
                },
                Action::Cancel,
            ) => {
                self.library = Panel::Name(privacy.edit_title(upload));
                self.status = None;
            }
            (Panel::Name(name), Action::Save) if !name.trim().is_empty() => {
                let title = name.clone();
                let Some(data) = self.completed() else { return };
                let (ticket, _) = self.begin("Saving analysis…", false);
                run(ctx, id, ticket, move |_| {
                    Ok(Outcome::Library(Change::Saved(saved::save_with_origin(
                        title, data,
                    )?)))
                });
            }
            (
                Panel::List {
                    search,
                    entries,
                    detail: None,
                },
                Action::Filter(value),
            ) if search.text != value => {
                search.text = value;
                search.refresh(entries);
                self.status = None;
            }
            (
                Panel::List {
                    search,
                    entries,
                    detail: None,
                },
                Action::Inside(enabled),
            ) if search.inside != enabled => {
                search.inside = enabled;
                search.refresh(entries);
                self.status = None;
            }
            (
                Panel::List {
                    entries,
                    search,
                    detail,
                },
                Action::Preview(key),
            ) if detail.is_none() => {
                if let Some(position) = entries
                    .iter()
                    .find(|e| e.id == key)
                    .and_then(|item| preview::Position::start(item, search))
                {
                    *detail = Some(Detail::Read(position, Default::default()));
                    self.status = None;
                }
            }
            (
                Panel::List {
                    entries,
                    detail: Some(Detail::Read(current, answer)),
                    ..
                },
                Action::Step(position, forward),
            ) if *current == position => {
                if let Some(next) = position.step(entries, forward) {
                    *current = next;
                    answer.take();
                }
            }
            (
                Panel::List {
                    entries,
                    detail: Some(Detail::Read(current, _)),
                    ..
                },
                Action::Resume(position),
            ) if *current == position => {
                if let Some(index) = entries.iter().position(|e| e.id == position.key) {
                    let item = entries.remove(index);
                    self.restore(item);
                }
            }
            (
                Panel::List {
                    entries,
                    detail: None,
                    ..
                },
                Action::Open(key),
            ) => {
                if let Some(index) = entries.iter().position(|e| e.id == key) {
                    let item = entries.remove(index);
                    self.restore(item);
                }
            }
            (
                Panel::List {
                    entries, detail, ..
                },
                Action::Delete(key),
            ) if detail.is_none() && entries.iter().any(|e| e.id == key) => {
                *detail = Some(Detail::Delete(key));
                self.status = None;
            }
            (
                Panel::List {
                    detail: Some(Detail::Delete(key)),
                    ..
                },
                Action::Confirm(selected),
            ) if *key == selected => {
                let (ticket, _) = self.begin("Deleting saved copy…", false);
                run(ctx, id, ticket, move |_| {
                    Ok(Outcome::Library(Change::Deleted(saved::remove(selected)?)))
                });
            }
            (
                Panel::List {
                    entries, detail, ..
                },
                Action::StartRename(position),
            ) if matches!(detail.as_ref(), Some(Detail::Read(current, _)) if *current == position) => {
                if let Some(item) = entries.iter().find(|item| item.id == position.key) {
                    *detail = Some(Detail::Rename {
                        position,
                        name: item.title.clone(),
                        ticket: Arc::new(()),
                    });
                    self.status = None;
                }
            }
            (
                Panel::List {
                    detail: Some(Detail::Rename { name, ticket, .. }),
                    ..
                },
                Action::EditName(input, value),
            ) if Arc::ptr_eq(ticket, &input) && *name != value => {
                *name = value;
                self.status = None;
            }
            (
                Panel::List {
                    entries,
                    detail:
                        Some(Detail::Rename {
                            position,
                            name,
                            ticket,
                        }),
                    ..
                },
                Action::Rename(key, value),
            ) if Arc::ptr_eq(ticket, &key) && *name == value => {
                let Some(item) = entries.iter().find(|item| item.id == position.key) else {
                    return;
                };
                let original = item.origin();
                if saved::check_name(entries, Some(original), &value).is_err() {
                    return;
                }
                let index = position.index;
                let (ticket, _) = self.begin("Renaming the saved analysis…", false);
                run(ctx, id, ticket, move |_| {
                    let (items, updated) = saved::rename(original, value)?;
                    Ok(Outcome::Library(Change::Renamed {
                        items,
                        original,
                        updated,
                        index,
                    }))
                });
            }
            (Panel::List { detail, .. }, Action::Cancel)
                if matches!(detail.as_ref(), Some(Detail::Rename { .. })) =>
            {
                if let Some(Detail::Rename { position, .. }) = detail.take() {
                    *detail = Some(Detail::Read(position, Default::default()));
                    self.status = None;
                }
            }
            (Panel::List { detail, .. }, Action::Cancel) if detail.is_some() => {
                *detail = None;
                self.status = None;
            }
            (_, Action::Cancel) => {
                self.library = Panel::Closed;
                self.status = None;
            }
            _ => (),
        }
    }

    pub(super) fn library_view(&self, id: TabId, ctx: &ViewContext<TerminalApp>) -> View {
        let idle = self.pending.is_none();
        let button = |label: &str, enabled: bool, action: fn() -> Action| {
            Button::new()
                .is_enabled(idle && enabled)
                .on_click(ctx.callback(move |_| event(id, action())))
                .content(label)
        };
        let heading = match self.library {
            Panel::Questions(_) => "Reuse a question",
            Panel::Name(_) => "Save analysis",
            Panel::Update { .. } => "Update saved analysis",
            Panel::List {
                detail: Some(Detail::Rename { .. }),
                ..
            } => "Rename saved analysis",
            Panel::Export { .. } => "Review Open WebUI copy",
            _ => SAVED,
        };
        let mut fields = vec![KeyedView::new(
            "header",
            TextBlock::new().text(heading).font_size(22.0),
        )];
        if let Some(status) = &self.status {
            fields.push(line("status", status));
        }
        match &self.library {
            Panel::Questions(picker) => picker.fields(self, &mut fields, id, ctx),
            Panel::Export {
                upload,
                privacy,
                ticket,
            } => {
                let ticket = ticket.clone();
                let server = upload.server();
                fields.extend([
                    line("destination", format!("{} · {}",approval_text_preview(&server.name,64),server.address)),
                    line("name",format!("New chat · {}",w11term::diagnostic_text::approval_multiline_text(upload.title()))),
                    line("retention","This creates a new chat on the displayed server. Its retention and access rules apply. Check the name, messages and model labels below for sensitive information. This action does not ask a model for a reply."),
                ]);
                match privacy {
                    ExportPrivacy::Original { addresses } if *addresses > 0 => {
                        let key = ticket.clone();
                        fields.push(line("chat_addresses",format!("Unmasked IP addresses in this chat ({addresses}). Check the title, messages and model IDs.")));
                        fields.push(KeyedView::new("mask_chat", Button::new()
                            .is_enabled(idle)
                            .on_click(ctx.callback(move |_| event(id, Action::MaskExport(key.clone()))))
                            .content("Mask chat IPs")));
                    }
                    ExportPrivacy::Masked { .. } => fields.push(line("chat_masked", "Masked recognized IP addresses in this copy only. Model IDs containing addresses are omitted. Check the new text before creating the chat.")),
                    _ => (),
                }
                fields.extend([
                    KeyedView::new(
                        "preview",
                        ScrollViewer::new()
                            .max_height(380.0)
                            .content(selectable_text(
                                upload.preview(),
                                "open-webui-export-preview",
                            )),
                    ),
                    KeyedView::new(
                        "actions",
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(8.0)
                            .children((
                                Button::new()
                                    .is_enabled(idle)
                                    .on_click(ctx.callback(move |_| {
                                        event(id, Action::Create(ticket.clone()))
                                    }))
                                    .content("Create new Open WebUI chat"),
                                button("Back", true, || Action::Cancel),
                            )),
                    ),
                ]);
            }
            Panel::Update { plan, ticket } => {
                let count = plan.additional_replies();
                let replies = if count == 1 {
                    "1 reply".to_owned()
                } else {
                    format!("{count} replies")
                };
                let ticket = ticket.clone();
                fields.push(line(
                    "title",
                    format!(
                        "Add {replies} to “{}”",
                        approval_text_preview(plan.title(), 96)
                    ),
                ));
                fields.push(line("details", "This adds completed questions, attachments and replies to your Windows-protected copy on this PC. Unsent edits stay in this tab. Choose Save as… to keep both copies or create a new Open WebUI chat."));
                fields.push(KeyedView::new(
                    "actions",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .is_enabled(idle)
                                .on_click(
                                    ctx.callback(move |_| {
                                        event(id, Action::Append(ticket.clone()))
                                    }),
                                )
                                .content("Update saved copy"),
                            button("Save as…", true, || Action::SaveAs),
                            button("Cancel", true, || Action::Cancel),
                        )),
                ));
            }
            Panel::Name(title) => {
                fields.push(line("details","Save a Windows-protected copy of the reviewed input, questions, attachments and replies on this PC. Unsent edits stay out of the copy."));
                fields.push(KeyedView::new(
                    "title",
                    TextBox::new()
                        .automation_name("Analysis name")
                        .placeholder_text("Analysis name")
                        .text(title)
                        .is_enabled(idle)
                        .on_text_changed(ctx.callback(move |text| event(id, Action::Title(text)))),
                ));
                fields.push(KeyedView::new(
                    "actions",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            button("Save protected copy", !title.trim().is_empty(), || {
                                Action::Save
                            }),
                            button(
                                "Review Open WebUI copy…",
                                !title.trim().is_empty(),
                                || Action::ReviewExport,
                            ),
                            button("Cancel", true, || Action::Cancel),
                        )),
                ));
            }
            Panel::List {
                entries,
                detail:
                    Some(Detail::Rename {
                        position,
                        name,
                        ticket,
                    }),
                ..
            } => {
                let Some(item) = entries.iter().find(|item| item.id == position.key) else {
                    return View::empty();
                };
                let error = saved::check_name(entries, Some(item.origin()), name).err();
                let input = ticket.clone();
                let apply = ticket.clone();
                let name = name.clone();
                fields.push(line(
                    "original",
                    format!(
                        "Rename “{}” on this PC",
                        approval_text_preview(&item.title, 96)
                    ),
                ));
                fields.push(KeyedView::new(
                    "rename",
                    TextBox::new()
                        .automation_name("New analysis name")
                        .text(&name)
                        .is_enabled(idle)
                        .on_text_changed(ctx.callback(move |value| {
                            event(id, Action::EditName(input.clone(), value))
                        })),
                ));
                if let Some(error) = &error {
                    fields.push(line("reason", error.to_string()));
                }
                fields.push(KeyedView::new(
                    "actions",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .is_enabled(idle && error.is_none())
                                .on_click(ctx.callback(move |_| {
                                    event(id, Action::Rename(apply.clone(), name.clone()))
                                }))
                                .content("Rename"),
                            button("Cancel", true, || Action::Cancel),
                        )),
                ));
            }
            Panel::List {
                entries,
                detail: Some(Detail::Delete(key)),
                ..
            } => {
                let key = *key;
                if let Some(item) = entries.iter().find(|item| item.id == key) {
                    fields.push(line("confirm",format!("Delete the saved copy of “{}” from this PC? Open conversations and recent analyses stay in memory.",approval_text_preview(&item.title,96))));
                    fields.push(KeyedView::new(
                        "actions",
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(8.0)
                            .children((
                                Button::new()
                                    .is_enabled(idle)
                                    .on_click(
                                        ctx.callback(move |_| event(id, Action::Confirm(key))),
                                    )
                                    .content("Delete saved copy"),
                                button("Cancel", true, || Action::Cancel),
                            )),
                    ));
                }
            }
            Panel::List {
                entries,
                detail: Some(Detail::Read(position, answer)),
                search,
            } => {
                preview::fields(
                    entries,
                    *position,
                    answer,
                    self.quote_target().map(|target| (search, target)),
                    id,
                    ctx,
                    &mut fields,
                );
            }
            Panel::List {
                entries, search, ..
            } => {
                fields.push(line("details","Preview or open a copy offline. Your edits stay in Recent analyses when you switch."));
                fields.push(KeyedView::new(
                    "tools",
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(8.0)
                        .children((
                            TextBox::new()
                                .automation_name("Search saved analyses")
                                .text(&search.text)
                                .placeholder_text(if search.inside {
                                    "Find a phrase in input, questions, attachments or replies"
                                } else {
                                    "Search names, questions or models"
                                })
                                .is_enabled(idle)
                                .on_text_changed(
                                    ctx.callback(move |value| event(id, Action::Filter(value))),
                                ),
                            Button::new()
                                .grid_column(1)
                                .is_enabled(idle)
                                .on_click(ctx.callback(move |_| event(id, Action::Cancel)))
                                .content("Back to analysis"),
                        )),
                ));
                fields.push(KeyedView::new(
                    "inside",
                    CheckBox::new()
                        .is_checked(search.inside)
                        .is_enabled(idle)
                        .on_is_checked_changed(
                            ctx.callback(move |enabled| event(id, Action::Inside(enabled))),
                        )
                        .content("Search transcript text"),
                ));
                fields.push(KeyedView::new("webui", webui::entry(id, idle, ctx)));
                let rows = search.rows(entries);
                if let Some(error) = search.error {
                    fields.push(line("error", error));
                } else if rows.is_empty() && idle && self.status.is_none() {
                    fields.push(line(
                        "empty",
                        if entries.is_empty() {
                            "No saved analyses yet"
                        } else {
                            "No matching saved analyses"
                        },
                    ));
                }
                for (item, snippet) in rows {
                    fields.push(KeyedView::new(
                        format!("analysis-{}", item.id),
                        row(item, snippet, id, idle, ctx),
                    ));
                }
            }
            _ => (),
        }
        ScrollViewer::new().content(
            StackPanel::new()
                .spacing(10.0)
                .max_width(760.0)
                .margin(16.0)
                .keyed_children(fields),
        )
    }
}

fn row(
    item: &Entry,
    snippet: Option<&str>,
    id: TabId,
    idle: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let key = item.id;
    let title = approval_text_preview(&item.title, 96);
    let time = chrono::DateTime::from_timestamp(item.saved_at, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M %:z")
                .to_string()
        })
        .unwrap_or_default();
    let task = item
        .transcript
        .task
        .purpose()
        .split(" · ")
        .next()
        .unwrap_or("Analysis");
    let count = item.transcript.turns.len();
    let mut summary = format!(
        "{task} · {count} {} · {time}",
        if count == 1 { "reply" } else { "replies" }
    );
    if let Some(cost) = billing::recorded_cost(item.transcript.turns.iter().map(|turn| &turn.reply))
    {
        summary.push_str(" · ");
        summary.push_str(&cost);
    }
    if let Some(snippet) = snippet {
        summary.push('\n');
        summary.push_str(snippet);
    }
    let remove = format!("Delete saved analysis {title}");
    let preview = format!("Preview saved analysis {title}");
    Grid::new()
        .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
        .column_spacing(8.0)
        .children((
            Button::new()
                .style(ButtonStyle::Subtle)
                .is_enabled(idle)
                .automation_name(format!("Open saved analysis {title}"))
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Left)
                .on_click(ctx.callback(move |_| event(id, Action::Open(key))))
                .content(
                    StackPanel::new().spacing(3.0).children((
                        TextBlock::new()
                            .text(title)
                            .font_weight(FontWeight::SEMI_BOLD)
                            .text_wrapping(TextWrapping::Wrap),
                        TextBlock::new()
                            .text(summary)
                            .font_size(12.0)
                            .foreground(Color::rgb(188, 192, 198))
                            .text_wrapping(TextWrapping::Wrap),
                    )),
                ),
            title_tools::button(&preview)
                .grid_column(1)
                .is_enabled(idle)
                .on_click(ctx.callback(move |_| event(id, Action::Preview(key))))
                .content(
                    FontIcon::new()
                        .glyph("\u{e890}")
                        .tooltip_with(title_tools::below(preview)),
                ),
            title_tools::button(&remove)
                .grid_column(2)
                .is_enabled(idle)
                .on_click(ctx.callback(move |_| event(id, Action::Delete(key))))
                .content(
                    FontIcon::new()
                        .glyph("\u{e74d}")
                        .tooltip_with(title_tools::below(remove)),
                ),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_displayed_part_can_be_staged_and_it_never_replaces_a_draft() {
        use preview::Position;
        let mut page = PageState::default();
        page.pane = Some((42, 7));
        page.question.push_str("What changed?");
        page.task = Some(Task::Viewport);
        page.evidence = "live".into();
        page.turns.push(Turn {
            output: None,
            question: String::new(),
            attachment: None,
            reply: Reply {
                text: "current".into(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        });
        let mut transcript = page.completed().unwrap();
        transcript.evidence = "saved input".into();
        transcript.turns[0].question = "private question".into();
        transcript.turns[0].attachment = Some(Attachment::Command("private output".into()));
        transcript.turns[0].reply.text = format!("first\r\n{}", "雪".repeat(openrouter::MAX_INPUT));
        let position = Position { key: 3, index: 0 };
        page.library = Panel::List {
            entries: vec![Entry {
                id: 3,
                title: "private title".into(),
                saved_at: 0,
                transcript,
            }],
            detail: Some(Detail::Read(position, Default::default())),
            search: Default::default(),
        };
        page.attach_saved(Position { key: 4, ..position }, SavedPart::Input);
        page.attach_saved(
            Position {
                index: 1,
                ..position
            },
            SavedPart::Reply,
        );
        assert!(page.attachment.is_none());
        page.attachment = Some(Attachment::Command("staged".into()));
        page.attach_saved(position, SavedPart::Attachment);
        assert_eq!(page.draft_text(), "staged");
        page.detach();
        page.attach_saved(position, SavedPart::Reply);
        assert!(matches!(page.library, Panel::Closed));
        assert!(page.bound_to(42, 7));
        assert_eq!(page.question, "What changed?");
        assert_eq!(page.evidence, "live");
        assert_eq!(page.turns[0].reply.text, "current");
        assert!(page.draft_text().starts_with("first\r雪"));
        assert!(!page.draft_text().contains("private"));
        // An imported draft may exceed the current review limit. Keep it
        // intact so the user can edit or explicitly raise the limit.
        assert_eq!(
            page.draft_text().len(),
            "first\r".len() + "雪".len() * openrouter::MAX_INPUT
        );
        page.detach();
        page.attach_saved(position, SavedPart::Reply);
        assert!(page.attachment.is_none());
    }

    #[test]
    fn saved_match_after_the_preview_limit_needs_the_current_search_and_an_empty_slot() {
        let mut page = PageState::default();
        page.pane = Some((42, 7));
        page.question = "Compare these readings".into();
        page.task = Some(Task::Viewport);
        page.turns.push(Turn {
            output: None,
            question: String::new(),
            attachment: None,
            reply: Reply {
                text: "current".into(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        });
        let mut transcript = page.completed().unwrap();
        transcript.turns[0].reply.text = format!(
            "private-before {}\na\nb\nneedle[1] 雪\nc\nd\nprivate-after",
            "y".repeat(openrouter::MAX_INPUT)
        );
        let position = preview::Position { key: 5, index: 0 };
        let entries = vec![Entry {
            id: 5,
            title: "saved".into(),
            saved_at: 0,
            transcript,
        }];
        let mut search = search::Search::default();
        search.inside = true;
        search.text = "needle".into();
        search.refresh(&entries);
        let old = search.passage(position).unwrap().1.ticket.clone();
        search.text = "NEEDLE[1]".into();
        search.refresh(&entries);
        let ticket = search.passage(position).unwrap().1.ticket.clone();
        page.library = Panel::List {
            entries,
            detail: Some(Detail::Read(position, Default::default())),
            search,
        };
        page.quote_saved_match(position, &old);
        page.quote_saved_match(
            preview::Position {
                index: 1,
                ..position
            },
            &ticket,
        );
        assert!(page.attachment.is_none());
        page.attachment = Some(Attachment::Command("existing".into()));
        page.quote_saved_match(position, &ticket);
        assert_eq!(page.draft_text(), "existing");
        page.detach();
        page.quote_saved_match(position, &ticket);
        assert!(matches!(
            page.attachment,
            Some(Attachment::Saved {
                saved: SavedPart::Reply,
                ..
            })
        ));
        assert_eq!(
            page.draft_text(),
            "[Excerpt from lines 2–6]\r[Earlier text omitted]\ra\rb\rneedle[1] 雪\rc\rd\r[Later text omitted]"
        );
        assert!(page.bound_to(42, 7) && page.review.is_none());
        assert_eq!(page.question, "Compare these readings");
    }

    #[test]
    fn saved_analysis_fits_each_completed_input_and_counts_quoted_context() {
        use openrouter::MAX_INPUT;
        let reopen = |evidence: &str, question: &str, attachment: &str, replies: usize| {
            let mut page = PageState::default();
            page.restore(Entry {
                id: 1,
                title: "Measurements".into(),
                saved_at: 0,
                transcript: Transcript {
                    task: Task::Viewport,
                    evidence: evidence.into(),
                    turns: (0..replies)
                        .map(|_| Exchange {
                            question: question.into(),
                            attachment: Some(Attachment::Command(attachment.into())),
                            reply: Reply {
                                text: "answer".into(),
                                model: None,
                                truncated: false,
                                usage: None,
                            },
                        })
                        .collect(),
                },
            });
            assert!(page.review.is_none() && page.pane.is_none());
            assert_eq!(page.turns.len(), replies);
            page
        };
        let exact = "x".repeat(MAX_INPUT);
        let larger = format!("{exact}雪");
        assert_eq!(
            reopen(&exact, &exact, &exact, 1).input_limit.bytes(),
            MAX_INPUT
        );
        for mut page in [
            reopen(&larger, "why", "log", 1),
            reopen("evidence", &larger, "log", 1),
            reopen("evidence", "why", &larger, 1),
            // Four fields fit individually and leave 52 bytes after the
            // replies and evidence. The two attachment headers exceed that.
            reopen("data", &exact, &exact[..MAX_INPUT - 34], 2),
        ] {
            assert_eq!(page.input_limit.bytes(), 512 * 1024);
            page.question = "Why?".into();
            assert!(page.context_usage().warning().is_none());
        }
        let full = reopen("data", &exact, &exact, 9);
        assert_eq!(full.input_limit.bytes(), openrouter::HARD_INPUT);
        assert!(full.context_usage().warning().is_some());
        assert_eq!(full.turns[8].question, exact);
    }

    #[test]
    fn saved_copy_only_carries_completed_exchanges_and_opens_detached() {
        let mut page = PageState::default();
        page.key.push_str("secret-key");
        page.task = Some(Task::Viewport);
        page.pane = Some((70123, 87456));
        page.command = Some(command::Line::Omitted(Zeroizing::new(
            "private-command".into(),
        )));
        page.attachment = Some(Attachment::Command("pending-output".into()));
        page.question = "unsent-question".into();
        page.evidence = "approved\rtext".into();
        assert!(page.completed().is_none());
        page.turns.push(Turn {
            output: None,
            question: "What changed?".into(),
            attachment: Some(Attachment::Command("reviewed-output".into())),
            reply: Reply {
                text: "answer".into(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        });
        let transcript = page.completed().unwrap();
        assert_eq!(transcript.evidence, "approved\ntext");
        let encoded = serde_json::to_string(&transcript).unwrap();
        for private in [
            "secret-key",
            "70123",
            "87456",
            "private-command",
            "pending-output",
            "unsent-question",
        ] {
            assert!(!encoded.contains(private));
        }
        page.restore(Entry {
            id: 1,
            title: "Local copy".into(),
            saved_at: 0,
            transcript,
        });
        let origin = page.saved_origin.unwrap();
        assert!(!origin.has_more(page.turns.len()) && origin.has_more(2));
        assert_eq!(page.evidence, "approved\rtext");
        assert_eq!(page.turns[0].attachment.as_deref(), Some("reviewed-output"));
        assert!(page.question.is_empty() && page.attachment.is_none());
        assert!(page.command.is_none() && page.review.is_none());
        assert!(page.pane.is_none() && page.source_tab.is_none());
        page.resume(page.sequence);
        assert!(page.saved_origin.is_none());
        assert_eq!(page.pane, Some((70123, 87456)));
        assert_eq!(page.question, "unsent-question");
        assert_eq!(page.draft_text(), "pending-output");
        assert_eq!(page.command.as_ref().unwrap().omitted(), "private-command");
        assert_eq!(
            serde_json::to_string(&page.completed().unwrap()).unwrap(),
            encoded
        );
        page.resume(page.sequence);
        assert_eq!(page.saved_origin, Some(origin));
    }
}
