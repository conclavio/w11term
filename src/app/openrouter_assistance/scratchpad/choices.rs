//! Collect suggestions from the latest reply without moving the reader's
//! scroll position. The only exit with commands is the editable SSH review.
use super::*;

pub(super) fn same_commands(a: &[Arc<str>], b: &[Arc<str>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| Arc::ptr_eq(x, y))
}

impl PageState {
    fn offered_checks(&self) -> Option<&[Arc<str>]> {
        let turn = self.turns.last()?;
        let checks = &turn.formatted.get()?.checks;
        let first = checks.first()?;
        (!turn.reply.truncated && checks.iter().any(|c| c != first)).then_some(checks)
    }

    pub(super) fn choices_button(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        source: Source,
        idle: bool,
    ) -> View {
        let Some(checks) = self.offered_checks() else {
            return View::empty();
        };
        let first = checks[0].clone();
        Button::new()
            .automation_name("Choose checks from reply")
            .is_enabled(idle && !self.redaction_pending())
            .on_click(ctx.callback(move |_| event(id, Edit::Choose(source, first.clone()))))
            .content("Choose checks…")
            .tooltip_with(title_tools::below(
                "Choose shell commands from the latest reply to review together",
            ))
    }

    pub(super) fn reply_choices(&self, source: Source, first: &Arc<str>) -> Option<Vec<Arc<str>>> {
        let checks = self.offered_checks()?;
        if self.check_source()? != source
            || self.redaction_pending()
            || !Arc::ptr_eq(first, &checks[0])
        {
            return None;
        }
        let mut seen = std::collections::HashSet::new();
        Some(checks.iter().filter(|c| seen.insert(*c)).cloned().collect())
    }

    pub(super) fn edit_choices(&mut self, edit: Edit) {
        let capacity = self.scratchpad.capacity();
        let Some(draft) = self.scratchpad.draft.as_ref() else {
            return;
        };
        let Some(options) = draft.choices.as_ref() else {
            return;
        };
        match edit {
            Edit::Cancel(ticket) if Arc::ptr_eq(&ticket, &draft.ticket) => {
                self.scratchpad.dismiss()
            }
            Edit::ToggleChoice(ticket, index, checked) if Arc::ptr_eq(&ticket, &draft.ticket) => {
                let Some(choice) = options.get(index) else {
                    return;
                };
                if checked && draft.commands.len() >= capacity {
                    return;
                }
                // Keep document order even when the last suggestion was selected first.
                let commands = options
                    .iter()
                    .filter(|c| {
                        if Arc::ptr_eq(c, choice) {
                            checked
                        } else {
                            draft.commands.contains(c)
                        }
                    })
                    .cloned()
                    .collect();
                self.scratchpad.draft.as_mut().unwrap().commands = commands;
            }
            Edit::ReviewChoices(ticket, selected)
                if Arc::ptr_eq(&ticket, &draft.ticket)
                    && (1..=capacity).contains(&selected.len())
                    && same_commands(&selected, &draft.commands)
                    && self
                        .reply_choices(draft.target.source, &options[0])
                        .is_some_and(|current| same_commands(&current, options)) =>
            {
                let draft = self.scratchpad.draft.as_mut().unwrap();
                draft.choices = None;
                draft.ticket = Arc::new(());
            }
            _ => {}
        }
    }
}

impl Draft {
    pub(super) fn choices_view(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        options: &[Arc<str>],
        pad: &State,
    ) -> View {
        let count = self.commands.len();
        let capacity = pad.capacity().min(options.len());
        let statuses = pad.results.choice_statuses();
        let rows = options.iter().enumerate().map(|(index, command)| {
            let ticket = self.ticket.clone();
            let checked = self.commands.contains(command);
            let label = approval_text_preview(command, 160);
            let status = statuses.get(command).map_or("", String::as_str);
            KeyedView::new(
                index,
                CheckBox::new()
                    .is_checked(checked)
                    .is_enabled(checked || count < capacity)
                    .automation_name(format!("Choose check {} · {label}", index + 1))
                    .automation_help_text(status)
                    .on_is_checked_changed(ctx.callback(move |checked| {
                        event(id, Edit::ToggleChoice(ticket.clone(), index, checked))
                    }))
                    .content(
                        StackPanel::new().children((
                            TextBlock::new()
                                .text(label)
                                .text_wrapping(TextWrapping::Wrap),
                            if status.is_empty() {
                                View::empty()
                            } else {
                                TextBlock::new()
                                    .font_size(12.0)
                                    .text(status)
                                    .text_wrapping(TextWrapping::Wrap)
                                    .into()
                            },
                        )),
                    ),
            )
        });
        let cancel = self.ticket.clone();
        let review = self.ticket.clone();
        let selected = self.commands.clone();
        StackPanel::new().spacing(6.0).children((
            TextBlock::new()
                .font_weight(FontWeight::SEMI_BOLD)
                .text(format!(
                    "Checks from latest reply · {count} of {capacity} selected"
                )),
            TextBlock::new()
                .text_wrapping(TextWrapping::Wrap)
                .text(format!(
                    "Review and edit the full commands before running on {}.",
                    self.target.label
                )),
            ScrollViewer::new()
                .max_height(144.0)
                .content(StackPanel::new().keyed_children(rows)),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    Button::new()
                        .on_click(ctx.callback(move |_| event(id, Edit::Cancel(cancel.clone()))))
                        .content("Cancel"),
                    Button::new()
                        .is_enabled(count > 0)
                        .on_click(ctx.callback(move |_| {
                            event(id, Edit::ReviewChoices(review.clone(), selected.clone()))
                        }))
                        .content("Review commands"),
                )),
        ))
    }
}
