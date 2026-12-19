use super::*;

impl Panel {
    pub(in crate::app::openrouter_assistance) fn view(
        &self,
        id: TabId,
        page: &PageState,
        ctx: &mut ViewContext<TerminalApp>,
        find_tag: String,
        can_save: bool,
    ) -> View {
        let following = self.follow.is_some();
        let idle = !following && page.pending.is_none() && self.latest.is_none();
        let button = |label: &str, enabled: bool, edit: fn(Arc<()>) -> Edit| {
            let ticket = self.ticket.clone();
            let destination = self.destination.clone();
            Button::new()
                .is_enabled(enabled)
                .on_click(
                    ctx.callback(move |_| event(id, ticket.clone(), edit(destination.clone()))),
                )
                .content(label)
        };
        let local = self.is_local();
        let setup = self.connection.is_none() && !local;
        let collecting = !self.collection.is_empty();
        let reviewing = self.collection.reviewing || self.collection.comparison.is_some();
        let back = if (local && (self.finder.is_some() || self.second_file.is_some()))
            || (self.connection.is_some() && (!collecting || reviewing || self.preview.is_some()))
        {
            button("Back", idle || following, |_| Edit::Back)
        } else {
            View::empty()
        };
        let follow = if following || self.can_follow() {
            let (label, glyph) = if following {
                ("Stop following", "\u{e769}")
            } else {
                ("Follow until finished", "\u{e768}")
            };
            let ticket = self.ticket.clone();
            title_tools::button(label)
                .is_enabled(idle || following)
                .on_click(ctx.callback(move |_| {
                    let edit = if following {
                        Edit::StopFollowing
                    } else {
                        Edit::Follow
                    };
                    event(id, ticket.clone(), edit)
                }))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(label))
        } else {
            View::empty()
        };
        let refresh = if self.connection.is_some() && self.preview.is_none() && !reviewing {
            button("Refresh", idle, Edit::List)
        } else if !local && self.preview.is_some() && self.finder.is_none() {
            let label = "Refresh command output";
            let ticket = self.ticket.clone();
            let revision = self.browser.revision;
            title_tools::button(label)
                .is_enabled(idle)
                .on_click(ctx.callback(move |_| event(id, ticket.clone(), Edit::Refresh(revision))))
                .content(FontIcon::new().glyph("\u{e72c}"))
                .tooltip_with(title_tools::below(label))
        } else {
            View::empty()
        };
        let find = if self.can_search() && self.finder.is_none() {
            let label = if local {
                "Find in diagnostic text"
            } else {
                "Find in Open Terminal output"
            };
            let ticket = self.ticket.clone();
            let version = self.staging.clone();
            title_tools::button(label)
                .is_enabled(idle)
                .on_click(
                    ctx.callback(move |_| event(id, ticket.clone(), Edit::Find(version.clone()))),
                )
                .content(FontIcon::new().glyph("\u{e721}"))
                .tooltip_with(title_tools::below(label))
        } else {
            View::empty()
        };
        let compare = self.second_file_button(id, idle, ctx);
        let close = button(
            if collecting {
                "Discard and close"
            } else {
                "Close"
            },
            true,
            |_| Edit::Close,
        );
        let navigation = |save: View| {
            KeyedView::new(
                "navigation",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        TextBlock::new()
                            .font_size(22.0)
                            .text(if local {
                                "Diagnostic text"
                            } else {
                                "Open Terminal output"
                            })
                            .text_wrapping(TextWrapping::Wrap),
                        StackPanel::new()
                            .grid_column(1)
                            .orientation(Orientation::Horizontal)
                            .spacing(8.0)
                            .children((save, compare, find, follow, refresh, back, close)),
                    )),
            )
        };
        let mut save_target = reviewing.then(|| self.collection.save_label());
        let mut header = Vec::new();
        if let Some(connection) = &self.connection {
            header.push(line(
                "server",
                format!("Read only · {}", connection.address()),
            ));
        }
        if let Some(status) = &page.status {
            header.push(line("status", status));
        }

        let mut fields = Vec::new();
        self.collection_fields(id, page, ctx, idle, &mut header, &mut fields);
        if setup {
            let address = self.ticket.clone();
            let session = self.ticket.clone();
            let key = self.ticket.clone();
            let session_owner = self.destination.clone();
            let key_owner = self.destination.clone();
            fields.extend([
                line("intro", "Browse existing commands and read their output. This connection cannot run commands. Nothing goes to a model until you review and send a request."),
                line("url-label", "Open Terminal URL · Use HTTPS or HTTP on 127.0.0.1."),
                KeyedView::new(
                    "address",
                    TextBox::new()
                        .automation_name("Open Terminal URL")
                        .placeholder_text("https://terminal.example.org")
                        .text(&self.address)
                        .is_enabled(idle)
                        .on_text_changed(ctx.callback(move |s| event(id, address.clone(), Edit::Address(s)))),
                ),
                KeyedView::new(
                    "session",
                    TextBox::new()
                        .automation_name("Open Terminal session ID")
                        .placeholder_text("Session ID (optional)")
                        .text(&self.session)
                        .is_enabled(idle)
                        .on_text_changed(ctx.callback(move |s| {
                            event(id, session.clone(), Edit::Session(session_owner.clone(), s))
                        })),
                ),
                line("key-label", "Open Terminal API key (optional) · Used only for this connection and never saved."),
                KeyedView::new(
                    "key",
                    PasswordBox::new()
                        .automation_name("Open Terminal API key")
                        .password_reveal_mode(PasswordRevealMode::Hidden)
                        .password(self.key.as_str())
                        .is_enabled(idle)
                        .on_password_changed(ctx.callback(move |s| {
                            event(id, key.clone(), Edit::Key(key_owner.clone(), Zeroizing::new(s)))
                        })),
                ),
                KeyedView::new(
                    "list",
                    Grid::new()
                        .columns([GridLength::Auto, GridLength::STAR])
                        .column_spacing(12.0)
                        .children((
                            button("List commands", idle && !self.address.trim().is_empty(), Edit::List),
                            TextBlock::new()
                                .grid_column(1)
                                .vertical_alignment(VerticalAlignment::Center)
                                .text_wrapping(TextWrapping::Wrap)
                                .text(self.access_label()),
                        )),
                ),
            ]);
        } else if reviewing {
            // The local review replaces the list, including its read controls.
        } else if let Some(second) = &self.second_file {
            self.file_pair_fields(id, second, idle, ctx, &mut fields);
        } else if let Some(finder) = &self.finder {
            save_target = self.search_fields(finder, id, page, ctx, find_tag, &mut fields);
        } else if let Some(preview) = &self.preview {
            if let Some(command) = preview.command(&self.rows) {
                let include = self.ticket.clone();
                let text = self.ticket.clone();
                let room = self.collection.room(page.input_limit);
                let plan = preview.plan_bytes(command, room, self.portion);
                let selected = plan
                    .selected(self.fitted)
                    .filter(|_| !local || !preview.text.trim().is_empty());
                save_target = (!local).then_some(if self.fitted {
                    ("Save Open Terminal excerpt…", selected.is_some())
                } else {
                    ("Save Open Terminal output…", true)
                });
                let action = |label: &'static str, enabled: bool, edit: fn(Arc<()>) -> Edit| {
                    let owner = self.ticket.clone();
                    let revision = self.staging.clone();
                    Button::new()
                        .is_enabled(idle && enabled)
                        .on_click(
                            ctx.callback(move |_| event(id, owner.clone(), edit(revision.clone()))),
                        )
                        .content(label)
                };
                let hint = if collecting {
                    "Keep this edited output with the other runs, then review the collection before attaching it.".into()
                } else if let Some(target) = page.quote_target() {
                    format!(
                        "Attach the edited output to your {target}. Check it for secrets before sending."
                    )
                } else {
                    "Start a new analysis with this output. Your previous edits stay in Recent analyses.".into()
                };
                if let Some(latest) = &self.latest {
                    fields.push(line("changed", format!(
                        "New output available · {}. Using it will replace your edits and may reveal text you removed.",
                        latest.status,
                    )));
                    fields.push(KeyedView::new(
                        "choose-snapshot",
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(8.0)
                            .children((
                                button("Keep edits", true, |_| Edit::Keep),
                                button("Use latest output", true, |_| Edit::Replace),
                            )),
                    ));
                } else if following {
                    fields.push(line("following", "Checking every 3 seconds while this tab is active. Stop following to edit or use the output."));
                } else {
                    fields.push(line("destination", hint));
                }
                let mut status = preview.status.clone();
                if preview.earlier {
                    status.push_str(" · Earlier snapshot");
                }
                if preview.truncated {
                    status.push_str(" · Partial output, earlier text omitted");
                }
                fields.push(line("result", status));
                fields.push(KeyedView::new(
                    "allowance",
                    page.input_limit_control(id, ctx, idle),
                ));
                if self.fitted {
                    fields.push(line("tail", if selected.is_some() {
                        "Review this excerpt before attaching it. Your full edited text is still available."
                    } else {
                        "No text fits this selection. Choose another section or show the full output."
                    }));
                    fields.push(KeyedView::new(
                        "fitted",
                        ScrollViewer::new()
                            .max_height(240.0)
                            .content(selectable_text(
                                selected.unwrap_or_default(),
                                "open-terminal-fitted-output",
                            )),
                    ));
                } else {
                    fields.push(KeyedView::new(
                        format!("output-{}", self.editor_revision),
                        TextBox::new()
                            .automation_name(if local {
                                "Diagnostic text preview"
                            } else {
                                "Open Terminal output preview"
                            })
                            .height(200.0)
                            .accepts_return(true)
                            .text_wrapping(TextWrapping::Wrap)
                            .text(&preview.text)
                            .is_enabled(idle)
                            .on_text_changed(
                                ctx.callback(move |s| event(id, text.clone(), Edit::Text(s))),
                            ),
                    ));
                    if !local {
                        fields.push(KeyedView::new(
                            "include",
                            CheckBox::new()
                                .is_checked(preview.include_command)
                                .is_enabled(idle)
                                .on_is_checked_changed(ctx.callback(move |checked| {
                                    event(id, include.clone(), Edit::Include(checked))
                                }))
                                .content("Include the command"),
                        ));
                        let limit = if preview.include_command {
                            usize::MAX
                        } else {
                            160
                        };
                        fields.push(KeyedView::new(
                            "command",
                            ScrollViewer::new()
                                .max_height(100.0)
                                .content(selectable_text(
                                    &approval_text_preview(command, limit),
                                    "",
                                )),
                        ));
                    }
                }
                let size = selected.map_or(plan.bytes, str::len);
                fields.push(line(
                    "size",
                    format!("{size} of {} bytes · Includes the source header", room),
                ));
                if plan.oversized && !self.fitted {
                    let reason = if plan.text.is_some() {
                        "Raise the input limit, shorten the text or choose which part to keep and select Fit to limit."
                    } else if preview.include_command {
                        "No text fits this selection. Choose another section, raise the input limit or omit the command."
                    } else {
                        "No text fits this selection. Choose another section, raise the input limit or shorten the text."
                    };
                    fields.push(line("reason", reason));
                }
                let portion = if plan.oversized {
                    let ticket = self.ticket.clone();
                    let version = self.staging.clone();
                    ComboBox::new()
                        .automation_name(if local {"Diagnostic text to keep"} else {"Open Terminal output to keep"})
                        .items_source(PORTIONS.map(|(_, title)| title).to_vec())
                        .selected_index(PORTIONS.iter().position(|&(fit, _)| fit == self.portion))
                        .is_enabled(idle)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index.map_or(Message::ControlIdle, |i| {
                                event(id, ticket.clone(), Edit::Portion(version.clone(), i))
                            })
                        }))
                        .tooltip_with(title_tools::below("Choose which parts of your edited output to keep when fitting the input limit."))
                } else {
                    View::empty()
                };
                fields.push(KeyedView::new(
                    "use",
                    StackPanel::new()
                        .spacing(8.0)
                        .orientation(Orientation::Horizontal)
                        .children((
                            if collecting {
                                View::empty()
                            } else {
                                action("Use as evidence", selected.is_some(), Edit::Use)
                            },
                            if local {
                                View::empty()
                            } else {
                                action("Keep and browse", selected.is_some(), Edit::KeepRun)
                            },
                            if self.fitted || plan.selected(true).is_some() {
                                action(
                                    if self.fitted {
                                        "Show full output"
                                    } else {
                                        "Fit to limit"
                                    },
                                    true,
                                    Edit::Fit,
                                )
                            } else {
                                View::empty()
                            },
                            portion,
                        )),
                ));
            } else {
                fields.push(line(
                    "missing",
                    "This command is no longer available. Go back to the list.",
                ));
            }
        } else if self.rows.is_empty() {
            if collecting {
                header.push(KeyedView::new(
                    "import-limit",
                    page.input_limit_control(id, ctx, idle),
                ));
            }
            fields.push(line(
                "instructions",
                "No commands found. Check the server and session ID. Only runs without an Open WebUI user ID are visible here.",
            ));
        } else {
            header.push(KeyedView::new(
                "import-limit",
                page.input_limit_control(id, ctx, idle),
            ));
            header.push(self.browser_controls(id, idle, ctx));
            let revision = self.browser.revision;
            if self.browser.visible().is_empty() {
                fields.push(line("empty", "No matching commands"));
            }
            for &index in self.browser.visible() {
                let row = &self.rows[index];
                let kept = self.collection.contains(&row.run_id());
                let ticket = self.ticket.clone();
                let mut status = match row.exit_code {
                    Some(code) => format!("{} · exit {code}", row.status),
                    None => row.status.clone(),
                };
                if kept {
                    status.push_str(" · Already kept");
                }
                fields.push(KeyedView::new(
                    format!("process-{index}"),
                    Button::new()
                        .automation_name(format!("Read output for command {}", index + 1))
                        .style(ButtonStyle::Subtle)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .horizontal_content_alignment(HorizontalAlignment::Left)
                        .is_enabled(idle && !kept)
                        .on_click(ctx.callback(move |_| {
                            event(id, ticket.clone(), Edit::Read(revision, index))
                        }))
                        .content(
                            StackPanel::new().spacing(3.0).children((
                                TextBlock::new()
                                    .text(approval_text_preview(&row.command, 160))
                                    .font_weight(FontWeight::SEMI_BOLD)
                                    .text_wrapping(TextWrapping::Wrap),
                                TextBlock::new().font_size(12.0).text(status),
                            )),
                        ),
                ));
            }
        }
        // Use the result already computed for the visible preview. Searching a
        // large log or fitting it a second time just to enable Save is costly.
        let save =
            if let Some((label, available)) = save_target {
                let ticket = self.ticket.clone();
                let version = self.staging.clone();
                title_tools::button(label)
                    .is_enabled(idle && can_save && available)
                    .on_click(ctx.callback(move |_| {
                        event(id, ticket.clone(), Edit::SaveText(version.clone()))
                    }))
                    .content(FontIcon::new().glyph("\u{e74e}"))
                    .tooltip_with(title_tools::below(label))
            } else {
                View::empty()
            };
        header.insert(0, navigation(save));
        // Reset the scroll offset on a new page, keeping the filter mounted
        // and focused. The list and the editable preview have separate roots.
        let body = if setup {
            "setup".into()
        } else if self.collection.comparison.is_some() {
            "review-changes".into()
        } else if reviewing {
            "review-outputs".into()
        } else if self.second_file.is_some() {
            "diagnostic-pair".into()
        } else if self.finder.is_some() {
            "output-find".into()
        } else if self.preview.is_some() {
            "preview".into()
        } else {
            format!("runs-{}", self.browser.revision)
        };
        Grid::new()
            .margin(16.0)
            .max_width(760.0)
            .row_spacing(12.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .keyed_children([
                KeyedView::new(
                    "header",
                    StackPanel::new().spacing(8.0).keyed_children(header),
                ),
                KeyedView::new(
                    body,
                    ScrollViewer::new()
                        .grid_row(1)
                        .content(StackPanel::new().spacing(6.0).keyed_children(fields)),
                ),
            ])
    }

    fn browser_controls(&self, id: TabId, idle: bool, ctx: &ViewContext<TerminalApp>) -> KeyedView {
        let revision = self.browser.revision;
        let step = |label: &'static str, glyph: &'static str, page: usize| {
            let ticket = self.ticket.clone();
            title_tools::button(label)
                .is_enabled(idle && page != self.browser.page && page < self.browser.pages())
                .on_click(
                    ctx.callback(move |_| event(id, ticket.clone(), Edit::Page(revision, page))),
                )
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(label))
        };
        let ticket = self.ticket.clone();
        let current = self.browser.page;
        KeyedView::new(
            "filter",
            Grid::new()
                .column_spacing(8.0)
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBox::new()
                        .automation_name("Filter Open Terminal commands")
                        .placeholder_text("Filter by command, status or exit code")
                        .text(&self.browser.filter)
                        .is_enabled(idle)
                        .on_text_changed(
                            ctx.callback(move |s| event(id, ticket.clone(), Edit::Filter(s))),
                        ),
                    StackPanel::new()
                        .grid_column(1)
                        .orientation(Orientation::Horizontal)
                        .spacing(4.0)
                        .children((
                            TextBlock::new()
                                .vertical_alignment(VerticalAlignment::Center)
                                .text(self.browser.range_label()),
                            if self.browser.pages() > 1 {
                                StackPanel::new()
                                    .orientation(Orientation::Horizontal)
                                    .children((
                                        step(
                                            "Previous commands",
                                            "\u{e76b}",
                                            current.saturating_sub(1),
                                        ),
                                        step("Next commands", "\u{e76c}", current + 1),
                                    ))
                            } else {
                                View::empty()
                            },
                        )),
                )),
        )
    }
}
