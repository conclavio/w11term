//! An editable review is bound to one live SSH destination. Adding a block
//! only edits this local list. Only Run can submit the exact reviewed vector.
use super::*;

impl Draft {
    pub(super) fn problem(&self) -> Option<String> {
        for (i, command) in self.commands.iter().enumerate() {
            if command.trim().is_empty() {
                return Some(format!(
                    "Enter check {} or select a shell block above.",
                    i + 1
                ));
            }
            if let Err(reason) = ReviewedCheck::validate(command) {
                return Some(format!("Check {} · {reason}", i + 1));
            }
            if self.commands[..i].contains(command) {
                return Some(format!(
                    "Check {} duplicates an earlier command. Edit or remove it.",
                    i + 1
                ));
            }
        }
        None
    }

    fn append(&mut self, command: Arc<str>, capacity: usize) {
        if !command.is_empty() && self.commands.contains(&command) {
            return;
        }
        if let Some(blank) = self.commands.iter_mut().find(|c| c.trim().is_empty()) {
            if command.is_empty() {
                return;
            }
            *blank = command;
        } else if self.commands.len() < capacity {
            self.commands.push(command);
        } else {
            return;
        }
        // Retire queued Run and native text events after changing the list.
        self.ticket = Arc::new(());
    }

    pub(super) fn view(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        page: &PageState,
        app: &TerminalApp,
    ) -> View {
        if let Some(choices) = &self.choices {
            return self.choices_view(id, ctx, choices, &page.scratchpad);
        }
        if let Some(picker) = &self.sets.picker {
            return picker.view(id, self, ctx, page.scratchpad.capacity());
        }
        if let Some(picker) = &self.saved {
            return picker.view(id, self, ctx, page.scratchpad.capacity());
        }
        if let Some(values) = &self.values {
            return values.view(id, ctx, self, app);
        }
        let count = self.commands.len();
        let group = count > 1;
        let capacity = page.scratchpad.capacity();
        let problem = self.problem();
        let folder = app.source_shell_folder(page.check_source(), &self.target);
        let fields = self.commands.iter().enumerate().map(|(index, command)| {
            let number = index + 1;
            let label = if index == 0 {
                "Scratchpad command".to_owned()
            } else {
                format!("Scratchpad command {number}")
            };
            let editor = self.ticket.clone();
            let remove = self.ticket.clone();
            let open = self.ticket.clone();
            let current = command.clone();
            KeyedView::new(
                index,
                Grid::new()
                    .rows([GridLength::Auto, GridLength::Auto])
                    .columns([
                        GridLength::Auto,
                        GridLength::STAR,
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::Auto,
                    ])
                    .column_spacing(if group { 6.0 } else { 0.0 })
                    .children((
                        if group {
                            TextBlock::new()
                                .text(number.to_string())
                                .vertical_alignment(VerticalAlignment::Center)
                                .into()
                        } else {
                            View::empty()
                        },
                        TextBox::new()
                            .grid_column(1)
                            .automation_name(label)
                            .placeholder_text("Enter a noninteractive shell command")
                            .accepts_return(true)
                            .text_wrapping(TextWrapping::Wrap)
                            .max_height(112.0)
                            .text(command.replace('\n', "\r"))
                            .on_text_changed(ctx.callback(move |text| {
                                event(id, Edit::Command(editor.clone(), index, text))
                            })),
                        title_tools::button(&format!("Choose saved command for check {number}"))
                            .grid_column(2)
                            .on_click(ctx.callback(move |_| {
                                event(
                                    id,
                                    Edit::Saved(
                                        open.clone(),
                                        saved::Action::Open(index, current.clone()),
                                    ),
                                )
                            }))
                            .content(FontIcon::new().glyph("\u{e8f1}"))
                            .tooltip_with(title_tools::below(
                                "Choose a saved command or save this check",
                            )),
                        if let Some(folder) = &folder {
                            folder.button(self, id, ctx, index)
                        } else {
                            View::empty()
                        },
                        if group {
                            title_tools::button(&format!("Remove check {number}"))
                                .grid_column(4)
                                .on_click(ctx.callback(move |_| {
                                    event(id, Edit::RemoveCheck(remove.clone(), index))
                                }))
                                .content(FontIcon::new().glyph("\u{e8bb}"))
                                .tooltip_with(title_tools::below(format!("Remove check {number}")))
                        } else {
                            View::empty()
                        },
                        self.alternative_view(page, id, ctx, index),
                    )),
            )
        });
        let cancel = self.ticket.clone();
        let run = self.ticket.clone();
        let commands = self.commands.clone();
        let hint = if count == capacity {
            if capacity == ReviewedCheck::MAX_GROUP {
                "Three checks selected. Remove one to choose another."
            } else {
                "These checks will fill the scratchpad."
            }
        } else {
            "Use Run in scratchpad on another shell block to add it here."
        };
        StackPanel::new().spacing(6.0).children((
            Grid::new().columns([GridLength::STAR, GridLength::Auto]).column_spacing(8.0).children((
                TextBlock::new().font_weight(FontWeight::SEMI_BOLD)
                    .text(format!("Run on {} · {}", self.target.label, if group { "Parallel SSH channels" } else { "Separate SSH channel" }))
                    .text_wrapping(TextWrapping::Wrap)
                    .vertical_alignment(VerticalAlignment::Center)
                    .tooltip_with(title_tools::below(self.target.fingerprint.clone())),
                self.check_sets_button(id, ctx),
            )),
            TextBlock::new().font_size(12.0).text_wrapping(TextWrapping::Wrap)
                .text(format!("Review every command. Fresh shell, no input, up to 180 seconds. Oversized streams keep the start and latest 2 KiB within the limit. {hint}")),
            page.input_limit_control(id, ctx, true),
            ScrollViewer::new().max_height(122.0).content(StackPanel::new().spacing(4.0).keyed_children(fields)),
            StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                Button::new().on_click(ctx.callback(move |_| event(id, Edit::Cancel(cancel.clone())))).content("Cancel"),
                if count < capacity {
                    self.add_control(page, id, ctx)
                } else { View::empty() },
                self.fill_button(id, ctx),
                Button::new().is_enabled(problem.is_none())
                    .on_click(ctx.callback(move |_| event(id, Edit::Run(run.clone(), commands.clone()))))
                    .content(if group { format!("Run {count} together") } else { "Run on SSH".into() }),
            )),
            if let Some(reason) = problem {
                TextBlock::new().text_wrapping(TextWrapping::Wrap).text(reason).into()
            } else { View::empty() },
        ))
    }
}

impl State {
    pub(super) fn capacity(&self) -> usize {
        results::MAX_CHECKS
            .saturating_sub(self.results.entries.len())
            .min(ReviewedCheck::MAX_GROUP)
    }

    pub(super) fn reviewed(&self, ticket: &Arc<()>, commands: &[Arc<str>]) -> Option<Source> {
        let draft = self.draft.as_ref()?;
        (Arc::ptr_eq(ticket, &draft.ticket)
            && draft.saved.is_none()
            && draft.sets.picker.is_none()
            && draft.choices.is_none()
            && draft.values.is_none()
            && (1..=self.capacity()).contains(&commands.len())
            && choices::same_commands(commands, &draft.commands)
            && draft.problem().is_none()
            && self.origin.is_none_or(|s| s == draft.target.source))
        .then_some(draft.target.source)
    }

    pub(in crate::app::openrouter_assistance) fn finish_group(
        &mut self,
        checks: Vec<Result<Completed, String>>,
    ) {
        let keeping = self.keeping();
        self.running = None;
        let first = self.results.entries.len();
        let mut details = Vec::new();
        for (index, result) in checks.into_iter().enumerate() {
            let status = match result.and_then(|done| self.record(done, keeping)) {
                Ok(summary) => format!("Result {} · {summary}", self.results.entries.len()),
                Err(reason) => format!("No result · {}", approval_text_preview(&reason, 220)),
            };
            details.push(format!("Check {} · {status}", index + 1));
        }
        if keeping {
            details.push(
                "Partial results start unchecked. Remote commands may still be running.".into(),
            );
        }
        let message = details.join("\n");
        if let Some(entry) = self.results.entries.get(first) {
            self.notice = Some(Notice {
                message,
                ticket: entry.ticket.clone(),
                anchor: Some(ElementRef::new()),
            });
        } else {
            self.fail(message);
        }
    }
}

impl PageState {
    pub(super) fn edit_check_review(&mut self, edit: Edit) {
        if self
            .scratchpad
            .draft
            .as_ref()
            .is_some_and(|d| d.choices.is_some())
        {
            return self.edit_choices(edit);
        }
        let capacity = self.scratchpad.capacity();
        if let Some(draft) = self.scratchpad.draft.as_mut() {
            if draft.values.is_some() {
                return draft.edit_values(edit);
            }
            if draft.saved.is_none()
                && let Edit::CheckSets(owner, action) = edit
            {
                return draft.edit_sets(
                    owner,
                    action,
                    capacity,
                    w11term::saved_check_sets::Library::path,
                );
            }
            if draft.sets.picker.is_some() {
                return;
            }
            if let Edit::Saved(owner, action) = edit {
                return draft.saved_action(owner, action, capacity);
            }
            if draft.saved.is_some() {
                return;
            }
            if let Edit::FillChecks(ticket, commands) = edit {
                return draft.start_values(ticket, &commands);
            }
        }
        if let Edit::Alternative(ticket, index, current) = edit {
            return self.replace_check(ticket, index, current);
        }
        if let Edit::AddAlternative(ticket, report, index) = edit {
            return self.add_alternative(ticket, report, index);
        }
        if matches!(edit, Edit::Review(_)) {
            // The Markdown buttons carry the identity of a rendered code block.
            // Never accept an arbitrary string from a callback as a suggestion.
            if let Some((source, command)) = self.check_draft(edit)
                && let Some(draft) = self.scratchpad.draft.as_mut()
                && source == draft.target.source
            {
                draft.append(command, capacity);
            }
            return;
        }
        let Some(draft) = self.scratchpad.draft.as_mut() else {
            return;
        };
        match edit {
            Edit::Command(ticket, index, value) if Arc::ptr_eq(&ticket, &draft.ticket) => {
                let value = value.replace("\r\n", "\n").replace('\r', "\n");
                if let Some(command) = draft.commands.get_mut(index)
                    && command.as_ref() != value
                {
                    *command = value.into();
                    draft.previous[index] = None;
                }
            }
            Edit::AddCheck(ticket) if Arc::ptr_eq(&ticket, &draft.ticket) => {
                draft.append(Arc::from(""), capacity)
            }
            Edit::RemoveCheck(ticket, index)
                if Arc::ptr_eq(&ticket, &draft.ticket)
                    && draft.commands.len() > 1
                    && index < draft.commands.len() =>
            {
                draft.commands.remove(index);
                draft.previous[index] = None;
                draft.previous[index..].rotate_left(1);
                draft.ticket = Arc::new(());
            }
            Edit::Cancel(ticket) if Arc::ptr_eq(&ticket, &draft.ticket) => {
                self.scratchpad.dismiss()
            }
            _ => {}
        }
    }

    pub(super) fn run_checks(
        &mut self,
        id: TabId,
        ctx: &ComponentContext<TerminalApp>,
        source: Source,
        target: TriageTarget,
        commands: Vec<Arc<str>>,
    ) {
        self.scratchpad.dismiss();
        let limit = self.input_limit.bytes();
        let (request, cancel) = self.begin("Running reviewed SSH checks…", true);
        self.status = None;
        let (progress, keep) = progress::Running::new(request.clone(), &commands);
        let latest = progress.latest.clone();
        self.pending.as_mut().unwrap().preview_timer = progress.timer(id, ctx);
        self.scratchpad.running = Some(progress);
        run(ctx, id, request, move |stopped| {
            let cancel = cancel.unwrap();
            let checks = target.run_reviewed_group(
                &commands,
                limit,
                || stopped() || cancel.load(Ordering::Acquire),
                |index, sample| latest.lock().unwrap()[index] = Some(sample),
                keep,
            )?;
            let mut completed = commands.into_iter().zip(checks).map(|(command, result)| {
                result.map(|check| Completed {
                    source,
                    command,
                    check,
                })
            });
            if completed.len() == 1 {
                Ok(Outcome::Check(completed.next().unwrap()?))
            } else {
                Ok(Outcome::Group(
                    completed.map(|r| r.map_err(|e| format!("{e:#}"))).collect(),
                ))
            }
        });
    }
}
