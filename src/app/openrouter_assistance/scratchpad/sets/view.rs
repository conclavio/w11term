use super::*;

impl Draft {
    fn set_action(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        action: Action,
    ) -> Callback<()> {
        let ticket = self.ticket.clone();
        ctx.callback(move |_| event(id, Edit::CheckSets(ticket.clone(), action.clone())))
    }

    pub(in crate::app::openrouter_assistance::scratchpad) fn check_sets_button(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        Button::new()
            .grid_column(1)
            .style(ButtonStyle::Subtle)
            .on_click(self.set_action(id, ctx, Action::Open(self.commands.clone())))
            .content("Check sets…")
            .tooltip_with(title_tools::below(
                "Save or load a named group of SSH checks",
            ))
    }
}

fn lines(commands: &[impl AsRef<str>]) -> View {
    ScrollViewer::new()
        .max_height(100.0)
        .content(
            StackPanel::new()
                .spacing(6.0)
                .keyed_children(commands.iter().enumerate().map(|(i, line)| {
                    KeyedView::new(
                        i,
                        Grid::new()
                            .columns([GridLength::Auto, GridLength::STAR])
                            .column_spacing(8.0)
                            .children((
                                TextBlock::new()
                                    .text((i + 1).to_string())
                                    .font_weight(FontWeight::SEMI_BOLD),
                                TextBlock::new()
                                    .grid_column(1)
                                    .is_text_selection_enabled(true)
                                    .text(approval_multiline_text(line.as_ref()))
                                    .text_wrapping(TextWrapping::Wrap),
                            )),
                    )
                })),
        )
}

fn note(text: &str) -> View {
    TextBlock::new()
        .font_size(12.0)
        .text_wrapping(TextWrapping::Wrap)
        .text(text)
        .into()
}

impl Picker {
    fn edit_view(
        &self,
        id: TabId,
        draft: &Draft,
        ctx: &ViewContext<TerminalApp>,
        index: usize,
        edited: &CheckSet,
    ) -> View {
        let action = |action| draft.set_action(id, ctx, action);
        let ticket = draft.ticket.clone();
        let problem = edited.validate().err();
        let changed = self.library.entries()[index] != *edited;
        let count = edited.commands.len();
        let rows = edited.commands.iter().enumerate().map(|(i, line)| {
            let number = i + 1;
            let owner = draft.ticket.clone();
            let up = format!("Move saved check {number} up");
            let remove = format!("Remove saved check {number}");
            KeyedView::new(
                i,
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                    .column_spacing(4.0)
                    .children((
                        TextBox::new()
                            .automation_name(format!("Saved check {number}"))
                            .placeholder_text(format!("Check {number}"))
                            .accepts_return(true)
                            .text_wrapping(TextWrapping::Wrap)
                            .max_height(96.0)
                            .text(line.replace('\n', "\r"))
                            .on_text_changed(ctx.callback(move |value| {
                                event(id, Edit::CheckSets(owner.clone(), Action::Change(i, value)))
                            })),
                        title_tools::button(&up)
                            .grid_column(1)
                            .is_enabled(i > 0)
                            .on_click(action(Action::MoveUp(i)))
                            .content(FontIcon::new().glyph("\u{e74a}"))
                            .tooltip_with(title_tools::below(up)),
                        title_tools::button(&remove)
                            .grid_column(2)
                            .is_enabled(count > 1)
                            .on_click(action(Action::DropCheck(i)))
                            .content(FontIcon::new().glyph("\u{e8bb}"))
                            .tooltip_with(title_tools::below(remove)),
                    )),
            )
        });
        StackPanel::new().spacing(6.0).children((
            TextBox::new()
                .automation_name("Check set name")
                .placeholder_text("Check set name")
                .text(&edited.name)
                .on_text_changed(ctx.callback(move |name| {
                    event(id, Edit::CheckSets(ticket.clone(), Action::Name(name)))
                })),
            ScrollViewer::new()
                .max_height(124.0)
                .content(StackPanel::new().spacing(4.0).keyed_children(rows)),
            problem.as_ref().map_or_else(
                || note("Saved in plain text on this device. Keep secrets out of the set."),
                |error| note(&format!("{error:#}")),
            ),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    Button::new()
                        .on_click(action(Action::Browse))
                        .content("Discard edits"),
                    Button::new()
                        .is_enabled(count < ReviewedCheck::MAX_GROUP)
                        .on_click(action(Action::AddCheck))
                        .content("Add check to set"),
                    Button::new()
                        .is_enabled(changed && problem.is_none())
                        .on_click(action(Action::Update(edited.clone())))
                        .content("Save changes to set"),
                )),
        ))
    }

    pub(in crate::app::openrouter_assistance::scratchpad) fn view(
        &self,
        id: TabId,
        draft: &Draft,
        ctx: &ViewContext<TerminalApp>,
        capacity: usize,
    ) -> View {
        let action = |action| draft.set_action(id, ctx, action);
        let back = || {
            Button::new()
                .on_click(action(Action::Browse))
                .content("Back to sets")
        };
        let ticket = draft.ticket.clone();
        let (heading, content) = match &self.page {
            Page::Browse => {
                let matches = self.matches();
                let list = if matches.is_empty() {
                    if self.library.entries().is_empty() {
                        note("Save the current checks to reuse them together in any SSH review.")
                    } else {
                        note("No matching check sets.")
                    }
                } else {
                    ScrollViewer::new().max_height(126.0).content(
                        StackPanel::new().keyed_children(matches.into_iter().map(|i| {
                            let set = &self.library.entries()[i];
                            let count = set.commands.len();
                            let noun = if count == 1 { "check" } else { "checks" };
                            KeyedView::new(i, Button::new()
                                .style(ButtonStyle::Subtle)
                                .horizontal_alignment(HorizontalAlignment::Stretch)
                                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                                .automation_name(format!("Preview check set {}", set.name))
                                .on_click(action(Action::Preview(i, self.query.clone())))
                                .content(Grid::new().columns([GridLength::STAR, GridLength::Auto]).column_spacing(8.0).children((
                                    TextBlock::new().text(&set.name).text_trimming(TextTrimming::CharacterEllipsis),
                                    TextBlock::new().grid_column(1).text(format!("{count} {noun}")),
                                ))))
                        }))
                    )
                };
                let problem = draft.problem();
                ("Check sets".to_string(), StackPanel::new().spacing(6.0).children((
                    if self.library.entries().is_empty() { View::empty() } else {
                        TextBox::new().automation_name("Search check sets").text(&self.query)
                            .placeholder_text("Search set names and checks")
                            .on_text_changed(ctx.callback(move |text| event(id, Edit::CheckSets(ticket.clone(), Action::Search(text)))))
                            .into()
                    },
                    list,
                    StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                        Button::new().on_click(action(Action::Close)).content("Back to check review"),
                        Button::new().is_enabled(problem.is_none()).on_click(action(Action::StartSave)).content("Save current checks…"),
                        if draft.can_restore_set() {
                            Button::new().on_click(action(Action::Restore)).content("Restore previous checks")
                        } else { View::empty() },
                    )),
                    problem.map_or_else(View::empty, |msg| note(&format!("Cannot save yet. {msg}"))),
                )))
            }
            Page::Save(name) => {
                ("Save current checks".to_string(), StackPanel::new().spacing(6.0).children((
                    note("Stored in plain text on this device. Remove secrets before saving. Only the set name and these commands are saved."),
                    lines(&draft.commands),
                    TextBox::new().automation_name("Check set name").placeholder_text("Check set name").text(name)
                        .on_text_changed(ctx.callback(move |value| event(id, Edit::CheckSets(ticket.clone(), Action::Name(value))))),
                    StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                        back(),
                        Button::new().is_enabled(!name.trim().is_empty())
                            .on_click(action(Action::Save(name.clone()))).content("Save set"),
                    )),
                )))
            }
            Page::Edit(index, edited) => (
                "Edit check set".to_owned(),
                self.edit_view(id, draft, ctx, *index, edited),
            ),
            Page::Preview(i) | Page::Remove(i) => {
                let set = &self.library.entries()[*i];
                let removing = matches!(self.page, Page::Remove(_));
                let fits = set.commands.len() <= capacity;
                let hint = if removing {
                    "Remove this saved set from this device? Your current checks stay in the review.".to_string()
                } else if !fits {
                    format!("Only {capacity} scratchpad slots available. Remove results before loading this set.")
                } else {
                    format!("Replace the unsent checks for {}. Review or edit them before running.", draft.target.label)
                };
                (set.name.clone(), StackPanel::new().spacing(6.0).children((
                    note(&hint),
                    lines(&set.commands),
                    StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                        back(),
                        if removing {
                            Button::new().on_click(action(Action::ConfirmRemove)).content("Confirm removal")
                        } else {
                            Button::new().is_enabled(fits).on_click(action(Action::Load)).content("Load for review")
                        },
                        if removing { View::empty() } else {
                            title_tools::button("Edit check set")
                                .on_click(action(Action::StartEdit))
                                .content(FontIcon::new().glyph("\u{e70f}"))
                                .tooltip_with(title_tools::below("Edit check set"))
                        },
                        if removing { View::empty() } else {
                            Button::new().on_click(action(Action::Remove)).content("Remove set…")
                        },
                    )),
                )))
            }
        };
        StackPanel::new().spacing(6.0).children((
            TextBlock::new()
                .font_weight(FontWeight::SEMI_BOLD)
                .text(heading)
                .text_wrapping(TextWrapping::Wrap),
            self.notice.as_deref().map_or_else(View::empty, note),
            content,
        ))
    }
}
