//! Collect suggestions from the current branch without moving the reader's
//! scroll position. The only exit with commands is the editable SSH review.
use super::*;

mod filter;

pub(super) fn same_commands(a: &[Arc<str>], b: &[Arc<str>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| Arc::ptr_eq(x, y))
}

pub(super) struct Offers {
    sequence: u64,
    turns: usize,
    pub(super) entries: Vec<(usize, Arc<str>)>,
    filter: filter::Filter,
}

impl Offers {
    fn current(&self, page: &PageState, source: Source) -> bool {
        let Some((_, first)) = self.entries.first() else {
            return false;
        };
        page.reply_choices(source, self.sequence, self.turns, first)
            .is_some_and(|now| {
                self.entries.len() == now.entries.len()
                    && self
                        .entries
                        .iter()
                        .zip(&now.entries)
                        .all(|((a, x), (b, y))| a == b && Arc::ptr_eq(x, y))
            })
    }
}

impl PageState {
    // answer_fields builds earlier replies even when collapsed. Only take
    // checks offered by that renderer, never commands from unparsed text.
    fn offered_checks(&self) -> impl Iterator<Item = (usize, &Arc<str>)> {
        self.turns
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, turn)| !turn.reply.truncated)
            .filter_map(|(index, turn)| Some((index + 1, &turn.formatted.get()?.checks)))
            .flat_map(|(number, checks)| checks.iter().map(move |check| (number, check)))
    }

    // The latest single suggestion already has a nearby Run button. A lone
    // suggestion in an older, collapsed reply is still worth surfacing here.
    fn choice_anchor(&self) -> Option<&Arc<str>> {
        let mut checks = self.offered_checks();
        let (number, first) = checks.next()?;
        (number < self.turns.len() || checks.any(|(_, c)| c != first)).then_some(first)
    }

    pub(super) fn choices_button(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        source: Source,
        idle: bool,
    ) -> View {
        let Some(first) = self.choice_anchor().cloned() else {
            return View::empty();
        };
        let sequence = self.sequence;
        let turns = self.turns.len();
        Button::new()
            .automation_name("Choose checks from reply")
            .is_enabled(idle && !self.redaction_pending())
            .on_click(
                ctx.callback(move |_| {
                    event(id, Edit::Choose(source, sequence, turns, first.clone()))
                }),
            )
            .content("Choose checks…")
            .tooltip_with(title_tools::below(
                "Choose shell commands from this conversation to review together",
            ))
    }

    pub(super) fn reply_choices(
        &self,
        source: Source,
        sequence: u64,
        turns: usize,
        first: &Arc<str>,
    ) -> Option<Offers> {
        if self.sequence != sequence
            || self.turns.len() != turns
            || self.check_source()? != source
            || self.redaction_pending()
            || !Arc::ptr_eq(first, self.choice_anchor()?)
        {
            return None;
        }
        let mut seen = std::collections::HashSet::new();
        let entries: Vec<_> = self
            .offered_checks()
            .filter(|(_, code)| seen.insert(*code))
            .map(|(number, code)| (number, code.clone()))
            .collect();
        Some(Offers {
            sequence,
            turns,
            filter: filter::Filter::new(entries.len()),
            entries,
        })
    }

    pub(super) fn edit_choices(&mut self, edit: Edit) {
        if matches!(edit, Edit::FilterChoices(..) | Edit::PageChoices(..)) {
            if let Some(draft) = self.scratchpad.draft.as_mut() {
                draft.filter_choices(edit, &self.scratchpad.results);
            }
            return;
        }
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
            Edit::ToggleChoice(ticket, index, checked)
                if Arc::ptr_eq(&ticket, &draft.ticket)
                    && options.filter.visible().contains(&index) =>
            {
                let Some((_, choice)) = options.entries.get(index) else {
                    return;
                };
                if options.sequence != self.sequence
                    || options.turns != self.turns.len()
                    || (checked && draft.commands.len() >= capacity)
                {
                    return;
                }
                // Keep chooser order even if the last suggestion was selected first.
                let commands = options
                    .entries
                    .iter()
                    .map(|(_, command)| command)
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
                    && options.current(self, draft.target.source) =>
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
        options: &Offers,
        pad: &State,
    ) -> View {
        let count = self.commands.len();
        let capacity = pad.capacity().min(options.entries.len());
        let statuses = pad.results.choice_statuses();
        let grouped = options.turns > 1;
        let visible = options.filter.visible();
        let rows = visible.iter().enumerate().flat_map(|(row, &index)| {
            let (number, command) = &options.entries[index];
            let ticket = self.ticket.clone();
            let checked = self.commands.contains(command);
            let label = approval_text_preview(command, 160);
            let status = statuses.get(command).map_or("", String::as_str);
            let heading = (grouped && (row == 0 || options.entries[visible[row - 1]].0 != *number))
                .then(|| {
                    KeyedView::new(
                        format!("reply-{number}"),
                        TextBlock::new()
                            .font_weight(FontWeight::SEMI_BOLD)
                            .text(format!("Reply {number}")),
                    )
                });
            let help = match (grouped, status.is_empty()) {
                (true, true) => format!("Reply {number}"),
                (true, false) => format!("Reply {number} · {status}"),
                _ => status.to_owned(),
            };
            let row = KeyedView::new(
                index,
                CheckBox::new()
                    .is_checked(checked)
                    .is_enabled(checked || count < capacity)
                    .automation_name(format!("Choose check {} · {label}", index + 1))
                    .automation_help_text(help)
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
            );
            heading.into_iter().chain(std::iter::once(row))
        });
        let cancel = self.ticket.clone();
        let review = self.ticket.clone();
        let selected = self.commands.clone();
        let title = if grouped {
            "Checks from this conversation"
        } else {
            "Checks from latest reply"
        };
        StackPanel::new().spacing(6.0).children((
            TextBlock::new()
                .font_weight(FontWeight::SEMI_BOLD)
                .text(format!("{title} · {count} of {capacity} selected")),
            options.filter.view(id, ctx, self, options),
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
