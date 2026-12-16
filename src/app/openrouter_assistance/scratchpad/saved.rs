//! Choose or save one command in the Windows user's existing library.
//! A choice changes the editor only. Run still verifies the reviewed draft.
use super::*;
use w11term::{
    diagnostic_text::approval_text,
    saved_commands::{Commands, Entry, valid_command_text},
    search::query::Query,
};

pub enum Action {
    Open(usize, Arc<str>),
    Back,
    Search(String),
    Pick(Arc<()>, usize),
    StartSave,
    Name(String),
    CancelSave,
}

pub(super) struct Picker {
    index: usize,
    entries: Vec<Entry>,
    query: String,
    revision: Arc<()>,
    error: Option<&'static str>,
    saving: Option<Naming>,
}

#[derive(Default)]
struct Naming {
    name: String,
    error: Option<String>,
}

const SAVED: &str = "Command saved. Return to the review to run it.";

fn can_save(command: &str) -> bool {
    valid_command_text(command) && ReviewedCheck::validate(command).is_ok()
}

fn load() -> anyhow::Result<Vec<Entry>> {
    Ok(entries(&Commands::load(&Commands::path()?)?))
}

fn entries(commands: &Commands) -> Vec<Entry> {
    commands
        .entries()
        .iter()
        .filter(|entry| ReviewedCheck::validate(&entry.text).is_ok())
        .cloned()
        .collect()
}

impl Picker {
    fn reload(&mut self, latest: anyhow::Result<Vec<Entry>>) {
        self.revision = Arc::new(());
        self.entries = latest.unwrap_or_else(|_| {
            self.error = Some("Could not read saved commands. Check Settings → Saved commands.");
            Vec::new()
        });
    }

    fn matches(&self) -> Vec<usize> {
        let query = Query::names_and_details(&self.query);
        if query.is_empty() {
            return (0..self.entries.len()).collect();
        }
        let mut rows = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let rank = query.rank_text_fields(
                    [(entry.name.as_str(), true), (entry.text.as_str(), true)].into_iter(),
                )?;
                Some((rank, index))
            })
            .collect::<Vec<_>>();
        rows.sort_by_key(|(rank, _)| *rank);
        rows.into_iter().map(|(_, index)| index).collect()
    }

    pub(super) fn view(&self, id: TabId, draft: &Draft, ctx: &ViewContext<TerminalApp>) -> View {
        let command = &draft.commands[self.index];
        if let Some(form) = &self.saving {
            let name = draft.ticket.clone();
            let save = name.clone();
            let cancel = name.clone();
            let revision = self.revision.clone();
            return StackPanel::new().spacing(6.0).children((
                TextBlock::new().font_weight(FontWeight::SEMI_BOLD)
                    .text(format!("Save check {} to commands", self.index + 1)),
                TextBlock::new().text_wrapping(TextWrapping::Wrap)
                    .text("Saved commands are stored in plain text on this device. Remove secrets before saving."),
                ScrollViewer::new().max_height(100.0)
                    .content(selectable_text(&approval_text(command), "scratchpad-command-to-save")),
                crate::app::saved_commands::name_form(
                    &form.name,
                    ctx.callback(move |value| event(id, Edit::Saved(name.clone(), Action::Name(value)))),
                    ctx.callback(move |_| event(id, Edit::SaveCommand(save.clone(), revision.clone()))),
                    ctx.callback(move |_| event(id, Edit::Saved(cancel.clone(), Action::CancelSave))),
                ),
                form.error.as_ref().map_or_else(View::empty, |reason| {
                    TextBlock::new().text(reason).text_wrapping(TextWrapping::Wrap).into()
                }),
            ));
        }
        let ticket = draft.ticket.clone();
        let save = ticket.clone();
        let back = ticket.clone();
        let matches = self.matches();
        let hint = self.error.unwrap_or(if self.entries.is_empty() {
            "No saved commands available for this check."
        } else if matches.is_empty() {
            "No matching saved commands."
        } else {
            "Choose a command to review. You can edit it before running."
        });
        let rows = matches.into_iter().map(|i| {
            let entry = &self.entries[i];
            let name = approval_text(&entry.name);
            let owner = draft.ticket.clone();
            let revision = self.revision.clone();
            KeyedView::new(
                i,
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Left)
                    .automation_name(format!("Choose saved check {name}"))
                    .on_click(ctx.callback(move |_| {
                        event(
                            id,
                            Edit::Saved(owner.clone(), Action::Pick(revision.clone(), i)),
                        )
                    }))
                    .content(
                        StackPanel::new().children((
                            TextBlock::new()
                                .text(name)
                                .font_weight(FontWeight::SEMI_BOLD)
                                .text_trimming(TextTrimming::CharacterEllipsis),
                            TextBlock::new()
                                .text(approval_text_preview(&entry.text, 128))
                                .font_size(12.0)
                                .text_wrapping(TextWrapping::Wrap),
                        )),
                    ),
            )
        });
        StackPanel::new().spacing(6.0).children((
            TextBlock::new()
                .text(format!(
                    "Saved commands · Check {} · {}",
                    self.index + 1,
                    draft.target.label
                ))
                .text_wrapping(TextWrapping::Wrap),
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    title_tools::button("Back to check review")
                        .on_click(
                            ctx.callback(move |_| {
                                event(id, Edit::Saved(back.clone(), Action::Back))
                            }),
                        )
                        .content(FontIcon::new().glyph("\u{e72b}"))
                        .tooltip_with(title_tools::below("Back to check review")),
                    TextBox::new()
                        .grid_column(1)
                        .automation_name("Search saved checks")
                        .placeholder_text("Search saved commands by name or text")
                        .text(&self.query)
                        .on_text_changed(ctx.callback(move |s| {
                            event(id, Edit::Saved(ticket.clone(), Action::Search(s)))
                        })),
                    if can_save(command) {
                        Button::new()
                            .grid_column(2)
                            .automation_name("Save this check")
                            .on_click(ctx.callback(move |_| {
                                event(id, Edit::Saved(save.clone(), Action::StartSave))
                            }))
                            .content("Save this check…")
                    } else {
                        View::empty()
                    },
                )),
            TextBlock::new()
                .font_size(12.0)
                .text(hint)
                .text_wrapping(TextWrapping::Wrap),
            ScrollViewer::new()
                .max_height(164.0)
                .content(StackPanel::new().keyed_children(rows)),
        ))
    }
}

impl Draft {
    pub(super) fn save_command(
        &mut self,
        ticket: &Arc<()>,
        revision: &Arc<()>,
        create: impl FnOnce(Entry) -> anyhow::Result<Commands>,
    ) -> Option<Commands> {
        let picker = self.saved.as_mut()?;
        let form = picker.saving.as_mut()?;
        let command = self.commands.get(picker.index)?;
        if !Arc::ptr_eq(ticket, &self.ticket)
            || !Arc::ptr_eq(revision, &picker.revision)
            || form.name.trim().is_empty()
            || !can_save(command)
        {
            return None;
        }
        picker.revision = Arc::new(());
        let entry = Entry {
            name: form.name.clone(),
            text: command.to_string(),
        };
        match create(entry) {
            Ok(commands) => {
                picker.entries = entries(&commands);
                picker.saving = None;
                picker.query.clear();
                picker.error = Some(SAVED);
                self.ticket = Arc::new(());
                Some(commands)
            }
            Err(error) => {
                form.error = Some(approval_text_preview(&format!("{error:#}"), 240));
                None
            }
        }
    }

    pub(super) fn choose_saved(
        &mut self,
        owner: Arc<()>,
        action: Action,
        read: impl FnOnce() -> anyhow::Result<Vec<Entry>>,
    ) {
        if !Arc::ptr_eq(&owner, &self.ticket) {
            return;
        }
        if let Some(picker) = &mut self.saved
            && let Some(form) = &mut picker.saving
        {
            match action {
                Action::Name(name) if form.name != name => {
                    form.name = name;
                    form.error = None;
                    picker.revision = Arc::new(());
                }
                Action::CancelSave => {
                    picker.saving = None;
                    self.ticket = Arc::new(());
                }
                _ => {}
            }
            return;
        }
        match action {
            Action::Open(index, current)
                if self.saved.is_none()
                    && self
                        .commands
                        .get(index)
                        .is_some_and(|c| Arc::ptr_eq(c, &current)) =>
            {
                let mut picker = Picker {
                    index,
                    query: String::new(),
                    revision: Arc::new(()),
                    entries: Vec::new(),
                    error: None,
                    saving: None,
                };
                picker.reload(read());
                self.saved = Some(picker);
            }
            Action::Back if self.saved.is_some() => self.saved = None,
            Action::StartSave => {
                let Some(picker) = &mut self.saved else {
                    return;
                };
                if !can_save(&self.commands[picker.index]) {
                    return;
                }
                picker.saving = Some(Naming::default());
                picker.revision = Arc::new(());
            }
            Action::Search(query) => {
                if let Some(picker) = &mut self.saved
                    && picker.query != query
                {
                    picker.query = query;
                    if picker.error == Some(SAVED) {
                        picker.error = None;
                    }
                    picker.revision = Arc::new(());
                }
                return;
            }
            Action::Pick(revision, i) => {
                let Some(picker) = &mut self.saved else {
                    return;
                };
                if !Arc::ptr_eq(&picker.revision, &revision) || !picker.matches().contains(&i) {
                    return;
                }
                let selected = &picker.entries[i];
                let latest = read();
                if !latest
                    .as_ref()
                    .is_ok_and(|entries| entries.contains(selected))
                {
                    picker.error = Some(
                        "That saved command changed. Review the updated list and choose again.",
                    );
                    picker.reload(latest);
                    return;
                }
                let index = picker.index;
                if self.commands[index].as_ref() != selected.text {
                    self.previous[index] = Some(self.commands[index].clone());
                    self.commands[index] = Arc::from(selected.text.as_str());
                }
                self.saved = None;
            }
            _ => return,
        }
        // Opening, closing or filling a row retires queued Run and text events.
        self.ticket = Arc::new(());
    }

    pub(super) fn saved_action(&mut self, ticket: Arc<()>, action: Action) {
        self.choose_saved(ticket, action, load)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Draft {
        Draft {
            ticket: Arc::new(()),
            target: Destination {
                source: (17, 3),
                tab: 4,
                group: 5,
                label: "SSH test".into(),
                fingerprint: "test key".into(),
            },
            commands: vec!["uptime".into(), "df -h".into()],
            previous: Default::default(),
            saved: None,
            choices: None,
        }
    }

    fn choices() -> anyhow::Result<Vec<Entry>> {
        Ok(vec![
            Entry {
                name: "System load".into(),
                text: "uptime".into(),
            },
            Entry {
                name: "Service logs".into(),
                text: "journalctl -u worker".into(),
            },
        ])
    }

    fn open(draft: &mut Draft) -> Arc<()> {
        let current = draft.commands[1].clone();
        draft.choose_saved(draft.ticket.clone(), Action::Open(1, current), choices);
        draft.ticket.clone()
    }

    #[test]
    fn confirmation_binds_the_command_and_name_and_rejects_stale_save_actions() {
        let mut d = draft();
        let original = d.commands.clone();
        let owner = open(&mut d);
        d.choose_saved(owner.clone(), Action::StartSave, choices);
        let naming = d.ticket.clone();
        d.choose_saved(naming.clone(), Action::Name("Disk".into()), choices);
        let old = d.saved.as_ref().unwrap().revision.clone();
        d.choose_saved(naming.clone(), Action::Name("Disk usage".into()), choices);
        let now = d.saved.as_ref().unwrap().revision.clone();
        let never = |_| panic!("stale write");
        assert!(d.save_command(&naming, &old, never).is_none());
        assert!(d.save_command(&owner, &now, never).is_none());
        d.choose_saved(naming.clone(), Action::Pick(now.clone(), 0), choices);
        assert!(
            d.save_command(&naming, &now, |_| anyhow::bail!("conflict"))
                .is_none()
        );
        assert!(d.save_command(&naming, &now, never).is_none());
        let picker = d.saved.as_ref().unwrap();
        let form = picker.saving.as_ref().unwrap();
        assert_eq!(form.name, "Disk usage");
        assert_eq!(form.error.as_deref(), Some("conflict"));
        let revision = picker.revision.clone();
        let commands = d
            .save_command(&naming, &revision, |entry| {
                assert_eq!(entry.name, "Disk usage");
                assert_eq!(entry.text, "df -h");
                Commands::try_from(vec![entry])
            })
            .unwrap();
        assert_eq!(commands.entries(), d.saved.as_ref().unwrap().entries);
        assert!(d.save_command(&naming, &revision, never).is_none());
        assert_eq!(d.commands, original);
        assert!(d.saved.as_ref().unwrap().saving.is_none());
    }

    #[test]
    fn save_requires_an_eligible_line_and_cancel_retires_the_confirmation() {
        for command in ["", "  ", "date\nuptime", "date\t-u", "echo \u{202e}secret"] {
            let mut d = draft();
            d.commands[1] = command.into();
            let owner = open(&mut d);
            d.choose_saved(owner, Action::StartSave, choices);
            assert!(d.saved.as_ref().unwrap().saving.is_none());
        }
        let mut d = draft();
        let owner = open(&mut d);
        d.choose_saved(owner, Action::StartSave, choices);
        let naming = d.ticket.clone();
        d.choose_saved(naming.clone(), Action::Name("Disk".into()), choices);
        let revision = d.saved.as_ref().unwrap().revision.clone();
        d.choose_saved(naming.clone(), Action::CancelSave, choices);
        assert!(
            d.save_command(&naming, &revision, |_| panic!("cancelled"))
                .is_none()
        );
        assert!(d.saved.as_ref().unwrap().saving.is_none());
    }

    #[test]
    fn filter_retires_old_rows_and_a_pick_only_replaces_the_chosen_command() {
        let mut state = State {
            draft: Some(draft()),
            ..Default::default()
        };
        let d = state.draft.as_mut().unwrap();
        let old = d.ticket.clone();
        let original = d.commands.clone();
        let owner = open(d);
        let stale = d.saved.as_ref().unwrap().revision.clone();
        assert!(state.reviewed(&old, &original).is_none());
        assert!(state.reviewed(&owner, &original).is_none());
        let d = state.draft.as_mut().unwrap();
        d.choose_saved(
            owner.clone(),
            Action::Search("srvclgs worker".into()),
            choices,
        );
        let picker = d.saved.as_ref().unwrap();
        assert_eq!(picker.matches(), [1]);
        let fresh = picker.revision.clone();
        d.choose_saved(owner.clone(), Action::Pick(stale, 1), choices);
        d.choose_saved(owner.clone(), Action::Pick(fresh.clone(), 0), choices);
        assert_eq!(d.commands, original);
        d.choose_saved(owner.clone(), Action::Pick(fresh, 1), choices);
        assert!(d.saved.is_none());
        assert_eq!(d.commands[0].as_ref(), "uptime");
        assert_eq!(d.commands[1].as_ref(), "journalctl -u worker");
        assert_eq!(d.previous[1].as_deref(), Some("df -h"));
        let d = state.draft.as_ref().unwrap();
        assert!(state.reviewed(&owner, &d.commands).is_none());
        assert_eq!(state.reviewed(&d.ticket, &d.commands), Some((17, 3)));
    }

    #[test]
    fn changed_or_missing_saved_commands_never_replace_the_draft() {
        let mut d = draft();
        let owner = open(&mut d);
        let pick = |d: &Draft| Action::Pick(d.saved.as_ref().unwrap().revision.clone(), 1);
        d.choose_saved(owner.clone(), pick(&d), || {
            let mut latest = choices()?;
            latest[1].text = "a different command".into();
            Ok(latest)
        });
        assert!(d.saved.as_ref().unwrap().error.is_some());
        d.choose_saved(owner.clone(), pick(&d), || anyhow::bail!("unreadable"));
        assert!(d.saved.as_ref().unwrap().entries.is_empty());
        d.choose_saved(owner, Action::Back, choices);
        assert!(d.saved.is_none());
        assert_eq!(d.commands[1].as_ref(), "df -h");
        assert!(d.previous[1].is_none());
    }
}
