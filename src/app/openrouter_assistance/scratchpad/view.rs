use super::*;

pub(super) struct SelectionMenu {
    id: TabId,
    version: Arc<()>,
    menu: Menu,
    cleanup: Menu,
}

impl State {
    fn result_menus(&self, id: TabId, ctx: &ViewContext<TerminalApp>) -> (Menu, Menu) {
        // Reactor retires a flyout if its callback changes during a redraw.
        let mut cached = self.selection_menu.borrow_mut();
        if let Some(previous) = &*cached
            && previous.id == id
            && Arc::ptr_eq(&previous.version, &self.revision)
        {
            return (previous.menu.clone(), previous.cleanup.clone());
        }
        let version = self.revision.clone();
        let options = self.results.selection_options();
        let menu = Menu::new(
            options
                .into_iter()
                .filter(|(group, _, enabled)| {
                    *enabled || !matches!(group, results::Group::ReportPairs)
                })
                .map(|(_, label, enabled)| command_menu_item(label, label, enabled))
                .collect::<Vec<_>>(),
            ctx.callback(move |choice: String| {
                let Some((group, _, true)) =
                    options.into_iter().find(|(_, name, _)| *name == choice)
                else {
                    return Message::ControlIdle;
                };
                event(id, Edit::SelectGroup(version.clone(), group))
            }),
        );
        let version = self.revision.clone();
        let selected = self.results.count_for(results::Scope::Selected);
        let unselected = self.results.entries.len() - selected;
        // Reactor sends the displayed label to the callback.
        const SELECTED: &str = "Remove selected results…";
        const UNSELECTED: &str = "Remove unselected results…";
        const ALL: &str = "Clear scratchpad…";
        let cleanup = Menu::new(
            [
                command_menu_item("selected", SELECTED, selected > 0),
                command_menu_item("unselected", UNSELECTED, unselected > 0),
                MenuItem::separator("clear"),
                command_menu_item("all", ALL, true),
            ],
            ctx.callback(move |choice: String| {
                let scope = match choice.as_str() {
                    SELECTED if selected > 0 => results::Scope::Selected,
                    UNSELECTED if unselected > 0 => results::Scope::Unselected,
                    ALL => results::Scope::All,
                    _ => return Message::ControlIdle,
                };
                event(id, Edit::ReviewRemoval(version.clone(), scope))
            }),
        );
        *cached = Some(SelectionMenu {
            id,
            version: self.revision.clone(),
            menu: menu.clone(),
            cleanup: cleanup.clone(),
        });
        (menu, cleanup)
    }

    // Pin the review below the scrolling response. Run and Cancel never
    // replace the Markdown document or lose the reader's place.
    pub(in crate::app::openrouter_assistance) fn with_bar(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        body: View,
        page: &PageState,
        app: &TerminalApp,
    ) -> View {
        let bar = if let Some(history) = &self.history {
            history.view(id, ctx, &self.results)
        } else if let Some(review) = &self.draft {
            review.view(id, ctx, page, app)
        } else if let Some(running) = &self.running {
            running.view(id, ctx)
        } else if let Some(sample) = &self.sample {
            let ticket = sample.ticket.clone();
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBlock::new()
                        .text(if sample.timed {
                            format!("Measuring SSH Health over 5 s · Pane {}…", sample.source.0)
                        } else {
                            format!("Collecting SSH Health · Pane {}…", sample.source.0)
                        })
                        .vertical_alignment(VerticalAlignment::Center),
                    Button::new()
                        .grid_column(1)
                        .on_click(
                            ctx.callback(move |_| event(id, Edit::StopHealth(ticket.clone()))),
                        )
                        .content("Stop collecting"),
                ))
        } else if let Some(notice) = &self.notice {
            let dismiss = notice.ticket.clone();
            let view = notice.ticket.clone();
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(8.0)
                .children((
                    TextBlock::new()
                        .text(&notice.message)
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                    if notice.anchor.is_some() {
                        Button::new()
                            .grid_column(1)
                            .is_enabled(page.pending.is_none())
                            .on_click(
                                ctx.callback(move |_| event(id, Edit::ViewResult(view.clone()))),
                            )
                            .content("View result")
                    } else {
                        View::empty()
                    },
                    title_tools::button("Dismiss scratchpad message")
                        .grid_column(2)
                        .on_click(ctx.callback(move |_| event(id, Edit::Dismiss(dismiss.clone()))))
                        .content(FontIcon::new().glyph("\u{e711}")),
                ))
        } else {
            View::empty()
        };
        Grid::new()
            .rows([GridLength::STAR, GridLength::Auto])
            .children((
                body,
                if self.busy() || self.notice.is_some() {
                    Border::new()
                        .grid_row(1)
                        .padding(Thickness::uniform(12.0))
                        .background(Color::rgb(38, 42, 47))
                        .content(
                            ScrollViewer::new()
                                .max_height(if self.draft.is_some() || self.history.is_some() {
                                    290.0
                                } else {
                                    250.0
                                })
                                .content(StackPanel::new().max_width(900.0).children([bar])),
                        )
                } else {
                    View::empty()
                },
            ))
    }
}

impl PageState {
    // Show the same result actions and command bar without rendering settings
    // or a review button for a provider the operator hasn't selected.
    pub(in crate::app::openrouter_assistance) fn local_checks_view(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        app: &TerminalApp,
        idle: bool,
    ) -> View {
        let mut fields = vec![KeyedView::new("heading", self.heading(id, app, ctx))];
        if self.source_tab.is_some() {
            fields.push(KeyedView::new(
                "return-to-source",
                panel_button(id, ctx)("Back to SSH pane", true, Action::BackToSource),
            ));
        }
        fields.push(line("purpose", "The saved provider is unavailable. Run checks here and choose a provider when you include results for analysis."));
        fields.push(KeyedView::new(
            "local-checks",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    self.input_limit_control(id, ctx, idle),
                    self.custom_check_button(id, ctx, app, idle),
                )),
        ));
        self.scratchpad_fields(id, ctx, app, idle, &mut fields);
        if let Some(status) = &self.status {
            fields.push(line("status", status));
        }
        let body = ScrollViewer::new().content(
            StackPanel::new()
                .spacing(8.0)
                .margin(12.0)
                .max_width(900.0)
                .keyed_children(fields),
        );
        self.scratchpad.with_bar(id, ctx, body, self, app)
    }

    pub(in crate::app::openrouter_assistance) fn custom_check_button(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        app: &TerminalApp,
        idle: bool,
    ) -> View {
        let turns = self.turns.len();
        let sequence = self.sequence;
        let revision = self.scratchpad.revision.clone();
        let health_revision = revision.clone();
        let Some(source) = self.check_source().filter(|&s| {
            app.suggestion_source(Some(s))
                .is_some_and(|(_, live)| !live.read_only.get())
        }) else {
            return View::empty();
        };
        StackPanel::new()
            .grid_column(1)
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .children((
                self.choices_button(id, ctx, source, idle),
                title_tools::button("Collect SSH Health")
                    .is_enabled(idle && !self.redaction_pending())
                    .on_click(ctx.callback(move |_| {
                        event(id, Edit::CollectHealth(source, sequence, turns, health_revision.clone()))
                    }))
                    .content(FontIcon::new().glyph("\u{e9d9}"))
                    .tooltip_with(title_tools::below(format!(
                        "Collect SSH Health from pane {} · Load, RAM, swap and pressure. Collect twice within 30 seconds for CPU, paging, disk and network activity.", source.0
                    ))),
                title_tools::button("Collect shell output")
                    .is_enabled(idle && !self.redaction_pending())
                    .on_click(ctx.callback(move |_| {
                        event(
                            id,
                            Edit::History(history::Action::Open(
                                source,
                                sequence,
                                turns,
                                revision.clone(),
                            )),
                        )
                    }))
                    .content(FontIcon::new().glyph("\u{e896}"))
                    .tooltip_with(title_tools::below(
                        "Collect completed commands from shell history into the scratchpad",
                    )),
                title_tools::button("New SSH scratchpad check")
                    .is_enabled(idle && !self.redaction_pending())
                    .on_click(ctx.callback(move |_| {
                        event(
                            id,
                            Edit::Custom {
                                source,
                                sequence,
                                turns,
                            },
                        )
                    }))
                    .content(FontIcon::new().glyph("\u{e756}"))
                    .tooltip_with(title_tools::below(
                        "Write your own SSH check in the scratchpad",
                    )),
            ))
    }

    pub(in crate::app::openrouter_assistance) fn scratchpad_fields(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        app: &TerminalApp,
        idle: bool,
        fields: &mut Vec<KeyedView>,
    ) {
        let pad = &self.scratchpad;
        let count = pad.results.entries.len();
        if count == 0 {
            return;
        }
        let find_all = pad.revision.clone();
        let save = pad.revision.clone();
        let (mut search_view, excerpt) = pad
            .finder
            .as_ref()
            .map(|finder| {
                let (view, target) = finder.view(id, ctx, self, idle, app.keyboard.find_tag());
                (Some(view), target)
            })
            .unwrap_or_default();
        let (save_label, save_tip) = if pad.finder.is_some() {
            (
                "Save scratchpad excerpt…",
                "Save only the numbered lines in the search preview, including displayed context",
            )
        } else if pad.comparison.is_some() {
            (
                "Save scratchpad differences…",
                "Save the current comparison as text, including only the pairs and lines shown",
            )
        } else {
            (
                "Save selected scratchpad results…",
                "Save the full text of checked edits locally. Check for secrets before sharing.",
            )
        };
        let (selection, cleanup) = pad.result_menus(id, ctx);
        let mut parts = vec![KeyedView::new(
            "header",
            Grid::new()
                .columns([
                    GridLength::STAR,
                    GridLength::Auto,
                    GridLength::Auto,
                    GridLength::Auto,
                    GridLength::Auto,
                    GridLength::Auto,
                ])
                .column_spacing(10.0)
                .children((
                    TextBlock::new()
                        .font_size(18.0)
                        .font_weight(FontWeight::SEMI_BOLD)
                        .text("Scratchpad"),
                    TextBlock::new()
                        .grid_column(1)
                        .vertical_alignment(VerticalAlignment::Center)
                        .text(if count == 1 {
                            "1 result".into()
                        } else {
                            format!("{count} results")
                        }),
                    if count > 1 {
                        title_tools::button("Select scratchpad results")
                            .grid_column(2)
                            .is_enabled(idle)
                            .content(FontIcon::new().glyph("\u{e762}").tooltip_with(
                                title_tools::below(
                                    "Select finished, failed or recent readings, or clear the selection",
                                ),
                            ))
                            .menu(selection)
                    } else {
                        View::empty()
                    },
                    if count > 1 && pad.finder.is_none() {
                        title_tools::button("Find across scratchpad results")
                            .grid_column(3)
                            .is_enabled(idle)
                            .on_click(
                                ctx.callback(move |_| event(id, Edit::FindAll(find_all.clone()))),
                            )
                            .content(FontIcon::new().glyph("\u{e721}"))
                            .tooltip_with(title_tools::below("Find across all scratchpad results"))
                    } else {
                        View::empty()
                    },
                    title_tools::button(save_label)
                        .grid_column(4)
                        .is_enabled(idle && app.export.pending.is_none() && pad.removal().is_none() && (excerpt.is_some() || pad.can_save_text()))
                        .on_click(ctx.callback(move |_| event(id, Edit::SaveText(save.clone(), excerpt.clone()))))
                        .content(FontIcon::new().glyph("\u{e74e}"))
                        .tooltip_with(title_tools::below(save_tip)),
                    title_tools::button("Clean up scratchpad")
                        .grid_column(5)
                        .is_enabled(idle)
                        .content(FontIcon::new().glyph("\u{e74d}").tooltip_with(title_tools::below(
                            "Remove selected or unselected results, or clear the scratchpad"
                        )))
                        .menu(cleanup),
                )),
        )];
        if let Some(review) = pad.removal() {
            let scope = match review.scope {
                results::Scope::Selected => "selected",
                results::Scope::Unselected => "unselected",
                results::Scope::All => "local",
            };
            let n = review.count;
            let noun = if n == 1 { "result" } else { "results" };
            let cancel = review.ticket.clone();
            let confirm = review.ticket.clone();
            parts.push(KeyedView::new(
                "confirm-removal",
                Grid::new().columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        TextBlock::new()
                            .text(format!("Remove {n} {scope} {noun}? {} will remain. Attached text stays unchanged.", count - n))
                            .vertical_alignment(VerticalAlignment::Center)
                            .text_wrapping(TextWrapping::Wrap),
                        Button::new().grid_column(1).is_enabled(idle)
                            .automation_name("Cancel scratchpad cleanup")
                            .on_click(ctx.callback(move |_| event(id, Edit::FinishRemoval(cancel.clone(), false))))
                            .content("Cancel"),
                        Button::new().grid_column(2).is_enabled(idle)
                            .automation_name("Confirm scratchpad cleanup")
                            .on_click(ctx.callback(move |_| event(id, Edit::FinishRemoval(confirm.clone(), true))))
                            .content(format!("Remove {n}")),
                    )),
            ));
        } else {
            parts.push(line("note", "Edit or uncheck local results before including a copy. After a reply, select a result again to reuse it."));
        }
        if pad.finder.as_ref().is_some_and(|f| f.all_results())
            && let Some(view) = search_view.take()
        {
            parts.push(KeyedView::new("all-matches", view));
        }
        for (index, entry) in pad.results.entries.iter().enumerate() {
            let check = entry.ticket.clone();
            let edit = entry.ticket.clone();
            let remove = entry.ticket.clone();
            let find = entry.ticket.clone();
            let recheck = entry.ticket.clone();
            let revision = pad.revision.clone();
            let number = pad.editor_number;
            let n = index + 1;
            let open = pad.editing.as_ref().is_some_and(|t| Arc::ptr_eq(t, &edit));
            let mut row = vec![KeyedView::new(
                "header",
                Grid::new()
                    .columns([
                        GridLength::STAR,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                    ])
                    .column_spacing(6.0)
                    .children((
                        CheckBox::new()
                            .is_enabled(idle)
                            .is_checked(entry.included)
                            .automation_name(format!("Include scratchpad result {n}"))
                            .on_is_checked_changed(ctx.callback(move |checked| {
                                event(id, Edit::Select(check.clone(), checked))
                            }))
                            .content(
                                StackPanel::new().children((
                                    TextBlock::new()
                                        .text(entry.heading())
                                        .text_trimming(TextTrimming::CharacterEllipsis),
                                    TextBlock::new()
                                        .font_size(12.0)
                                        .text(&entry.timing)
                                        .text_trimming(TextTrimming::CharacterEllipsis)
                                        .tooltip_with(title_tools::below(&entry.timing)),
                                )),
                            ),
                        if open && pad.finder.is_none() {
                            title_tools::button(&format!("Find in scratchpad result {n}"))
                                .grid_column(1)
                                .is_enabled(idle)
                                .on_click(
                                    ctx.callback(move |_| {
                                        event(id, Edit::Find(find.clone(), number))
                                    }),
                                )
                                .content(FontIcon::new().glyph("\u{e721}"))
                                .tooltip_with(title_tools::below(
                                    "Find in this result and attach nearby lines",
                                ))
                        } else {
                            View::empty()
                        },
                        if open
                            && pad.finder.is_none()
                            && entry.can_recheck()
                            && pad.origin.is_some()
                            && self.check_source() == pad.origin
                        {
                            title_tools::button(&format!("Review scratchpad check {n} again"))
                                .grid_column(2)
                                .is_enabled(idle && !self.redaction_pending())
                                .on_click(ctx.callback(move |_| {
                                    event(
                                        id,
                                        Edit::Recheck(recheck.clone(), number, revision.clone()),
                                    )
                                }))
                                .content(FontIcon::new().glyph("\u{e72c}"))
                                .tooltip_with(title_tools::below(
                                    "Review this command again before running a new check",
                                ))
                        } else if open && entry.shell_id().is_some() && pad.finder.is_none() {
                            let close = pad.original.as_ref().map(|panel| panel.owner.clone());
                            let (title, glyph) = if close.is_some() {
                                ("Hide original output", "\u{e8bb}")
                            } else {
                                ("View original output", "\u{e890}")
                            };
                            title_tools::button(&format!("{title} for scratchpad result {n}"))
                                .grid_column(2)
                                .is_enabled(idle)
                                .on_click(ctx.callback(move |_| {
                                    event(id, match &close {
                                        Some(owner) => Edit::CloseOriginal(owner.clone()),
                                        None => Edit::ShowOriginal(recheck.clone(), number),
                                    })
                                }))
                                .content(FontIcon::new().glyph(glyph))
                                .tooltip_with(title_tools::below(title))
                        } else if open && entry.is_health() && pad.finder.is_none()
                            && pad.origin.is_some() && self.check_source() == pad.origin
                        {
                            Button::new()
                                .grid_column(2)
                                .is_enabled(idle && self.can_measure_health(&recheck, number, &revision))
                                .on_click(ctx.callback(move |_| {
                                    event(id, Edit::MeasureHealth(recheck.clone(), number, revision.clone()))
                                }))
                                .content("Measure 5 s")
                                .tooltip_with(title_tools::below(
                                    "Measure CPU, paging, disk and network activity over five seconds using two fresh SSH Health readings.",
                                ))
                        } else {
                            View::empty()
                        },
                        Button::new()
                            .grid_column(3)
                            .is_enabled(idle)
                            .automation_name(format!("Edit scratchpad result {n}"))
                            .on_click(ctx.callback(move |_| event(id, Edit::Expand(edit.clone()))))
                            .content(if open { "Collapse" } else { "View and edit" }),
                        title_tools::button(&format!("Remove scratchpad result {n}"))
                            .grid_column(4)
                            .is_enabled(idle)
                            .on_click(
                                ctx.callback(move |_| event(id, Edit::Remove(remove.clone()))),
                            )
                            .content(FontIcon::new().glyph("\u{e74d}"))
                            .tooltip_with(title_tools::below("Remove result")),
                    )),
            )];
            if open {
                if let Some(panel) = &pad.original {
                    row.push(KeyedView::new(
                        format!("original-{number}-{}", panel.page),
                        panel.view(id, ctx, app, self, entry),
                    ));
                }
                let name = entry.ticket.clone();
                row.push(KeyedView::new(
                    format!("local-name-{number}"),
                    TextBox::new()
                        .automation_name(format!("Local name for scratchpad result {n}"))
                        .placeholder_text("Local name, e.g. Before restart")
                        .is_enabled(idle)
                        .text(&entry.local_name)
                        .on_text_changed(ctx.callback(move |s| event(id, Edit::LocalName(name.clone(), number, s))))
                        .tooltip_with(title_tools::below("Up to 64 characters. Only shown in the scratchpad. Clear to restore the original label.")),
                ));
                let text = entry.ticket.clone();
                row.push(KeyedView::new(
                    format!("editor-{number}"),
                    TextBox::new()
                        .automation_name(format!("Scratchpad result {n}"))
                        .height(180.0)
                        .is_enabled(idle)
                        .accepts_return(true)
                        .text_wrapping(TextWrapping::Wrap)
                        .text(&entry.text)
                        .on_text_changed(
                            ctx.callback(move |s| event(id, Edit::Text(text.clone(), number, s))),
                        ),
                ));
                if let Some(view) = search_view.take() {
                    row.push(KeyedView::new("match", view));
                } else if pad.finder.is_none()
                    && entry.can_append()
                    && !self.edit_primary
                    && matches!(self.attachment, Some(Attachment::Scratchpad { .. }))
                {
                    row.push(match self.result_addition() {
                        Ok((text, target)) => {
                            let revision = pad.revision.clone();
                            KeyedView::new("add-result", Button::new()
                                .automation_name(format!("Add full scratchpad result {n}"))
                                .is_enabled(idle)
                                .on_click(ctx.callback(move |_| event(id, Edit::AppendResult(revision.clone(), number, target))))
                                .content(format!("Add full result · {} bytes", text.len()))
                                .tooltip_with(title_tools::below("Append this edited result to the attachment and keep earlier edits")))
                        }
                        Err(reason) => line("add-result-hint", reason),
                    });
                }
            }
            let mut anchor = Grid::new();
            if let Some(target) = pad
                .notice
                .as_ref()
                .filter(|notice| Arc::ptr_eq(&notice.ticket, &entry.ticket))
                .and_then(|notice| notice.anchor.as_ref())
            {
                anchor = anchor.element_ref(target);
            }
            parts.push(KeyedView::new(
                format!("check-{n}"),
                anchor.children((StackPanel::new().spacing(6.0).keyed_children(row),)),
            ));
        }
        let can_attach = self.can_attach_scratchpad();
        if let Some(originals) = self.originals_control(app, id, ctx, idle) {
            parts.push(KeyedView::new("matching-originals", originals));
        }
        let selected = self.repeat_count();
        if pad.comparison.is_none() && (can_attach || selected.is_some()) {
            let version = pad.revision.clone();
            let (mut caption, excerpt) = if can_attach {
                pad.summary(self.input_limit.bytes())
            } else {
                (
                    "Repeating keeps your draft. Add new readings when ready.".into(),
                    None,
                )
            };
            let compare = pad.revision.clone();
            let repeat = pad.revision.clone();
            if let Some(count) = selected.filter(|&n| n > pad.capacity()) {
                caption.push_str(&format!(
                    " · Repeating needs {count} free slots. Remove earlier results first."
                ));
            }
            parts.push(KeyedView::new(
                "size",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        TextBlock::new()
                            .text(caption)
                            .text_wrapping(TextWrapping::Wrap)
                            .vertical_alignment(VerticalAlignment::Center),
                        if let Some(count) = selected {
                            Button::new()
                                .grid_column(1)
                                .automation_name("Review selected checks again")
                                .is_enabled(idle && count <= pad.capacity())
                                .on_click(ctx.callback(move |_| {
                                    event(id, Edit::RecheckSelected(repeat.clone()))
                                }))
                                .content(format!("Review {count} again"))
                                .tooltip_with(title_tools::below(
                                    "Review the selected commands together before repeating them",
                                ))
                        } else {
                            View::empty()
                        },
                        if can_attach && let Some(pairs) = pad.results.pairs() {
                            let caption = if pairs.len() == 1 {
                                "Compare".to_owned()
                            } else {
                                format!("Compare {} pairs", pairs.len())
                            };
                            Button::new()
                                .grid_column(2)
                                .automation_name("Compare selected results")
                                .is_enabled(idle)
                                .on_click(
                                    ctx.callback(move |_| {
                                        event(id, Edit::Compare(compare.clone()))
                                    }),
                                )
                                .content(caption)
                                .tooltip_with(title_tools::below(
                                    "Compare two results or match repeated checks by command",
                                ))
                        } else {
                            View::empty()
                        },
                    )),
            ));
            if let Some(excerpt) = excerpt {
                let label = if excerpt {
                    "Include excerpts"
                } else {
                    "Include scratchpad results"
                };
                let include = Button::new()
                    .is_enabled(idle)
                    .on_click(
                        ctx.callback(move |_| event(id, Edit::Include(version.clone(), excerpt))),
                    )
                    .content(label);
                let buttons = if pad.results.summaries(self.input_limit.bytes()).is_some() {
                    let revision = pad.revision.clone();
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            include,
                            Button::new()
                                .automation_name("Include local summaries only")
                                .is_enabled(idle)
                                .on_click(ctx.callback(move |_| {
                                    event(id, Edit::IncludeSummaries(revision.clone()))
                                }))
                                .content("Summaries only")
                                .tooltip_with(title_tools::below(
                                    "Stage the selected local summaries for review. Keep commands and raw output local.",
                                )),
                        ))
                } else {
                    include
                };
                parts.push(KeyedView::new("include", buttons));
            }
        }
        if let Some(preview) = &pad.comparison {
            parts.push(KeyedView::new(
                "comparison",
                preview.view(self, id, ctx, idle),
            ));
        } else if self.redaction_pending() {
            parts.push(line(
                "redaction",
                "Apply or clear the pending redaction before including scratchpad results.",
            ));
        } else if !can_attach && self.attachment.is_none() && self.evidence.trim().is_empty() {
            parts.push(line(
                "empty",
                "Enter the original evidence before including scratchpad results.",
            ));
        } else if matches!(self.attachment, Some(Attachment::Scratchpad { .. }))
            && !self.edit_primary
            && pad.finder.is_none()
            && pad.removal().is_none()
            && pad
                .results
                .entries
                .iter()
                .any(|e| e.included && e.can_append())
        {
            match self.selected_addition() {
                Ok(addition) => {
                    let revision = pad.revision.clone();
                    let target = addition.target;
                    let count = addition.indices.len();
                    let skipped = pad.results.entries.iter().filter(|e| e.included).count() - count;
                    let numbers = addition
                        .indices
                        .iter()
                        .map(|i| (i + 1).to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    let label = if count == 1 {
                        "Add 1 result".into()
                    } else {
                        format!("Add {count} results")
                    };
                    let mut caption =
                        format!("Append in full · {numbers} · {} bytes", addition.text.len());
                    if skipped > 0 {
                        caption.push_str(&format!(" · {skipped} already included"));
                    }
                    parts.push(KeyedView::new(
                        "append-selected",
                        Button::new()
                            .automation_name("Add selected scratchpad results")
                            .is_enabled(idle)
                            .on_click(ctx.callback(move |_| {
                                event(id, Edit::AppendSelected(revision.clone(), target))
                            }))
                            .content(label)
                            .tooltip_with(title_tools::below(
                                "Append the full text of the new selections and keep earlier edits",
                            )),
                    ));
                    parts.push(line("staged", caption));
                }
                Err(reason) => parts.push(line("staged", reason)),
            }
        } else if self.attachment.is_some() && selected.is_none() {
            let hint = if matches!(self.attachment, Some(Attachment::Scratchpad { .. })) {
                "Open a new result to add it in full, or use Find to add a match. Your attachment keeps its edits."
            } else {
                "A separate attachment is already staged. Changes here only affect the next copy."
            };
            parts.push(line("staged", hint));
        }
        fields.push(KeyedView::new(
            "scratchpad",
            Border::new()
                .padding(Thickness::uniform(12.0))
                .background(Color::rgb(31, 35, 39))
                .content(StackPanel::new().spacing(6.0).keyed_children(parts)),
        ));
    }
}
