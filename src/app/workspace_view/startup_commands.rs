//! Review a saved or completed command in the startup editor. Selecting a row
//! never changes the live pane, sends input or writes the workspace.
use super::*;
use std::{collections::HashSet, sync::Weak};
use w11term::{
    diagnostic_text::{approval_text, path_preview},
    events::CommandLink,
    saved_commands::{Entry, valid_command_text},
    search::query::Query,
    terminal::Snapshot,
};
use wezterm_term::CompletedCommand;

pub(super) struct Picker {
    token: Arc<()>,
    before: StartupFields,
    query: String,
    use_directory: bool,
}

pub enum Action {
    Open,
    Cancel,
    Search(String),
    Directory(bool),
    Select(Arc<Choice>, bool),
}

pub enum Choice {
    Saved(Entry),
    Recent {
        link: CommandLink,
        transport: u64,
        entry: Weak<CompletedCommand>,
        text: String,
        directory: Option<String>,
        status: String,
    },
}

fn eligible(text: &str) -> bool {
    valid_command_text(text) && approval_text(text) == text
}

fn directory(entry: &CompletedCommand, host: &str) -> Option<String> {
    let path = file_drawer::shell_directory(entry.reported_directory.as_deref(), host)?;
    (approval_text(&path) == path).then_some(path)
}

impl Choice {
    fn text(&self) -> &str {
        match self {
            Self::Saved(entry) => &entry.text,
            Self::Recent { text, .. } => text,
        }
    }

    fn folder(&self) -> Option<&str> {
        match self {
            Self::Recent { directory, .. } => directory.as_deref(),
            _ => None,
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Saved(entry) => format!("Saved · {}", approval_text(&entry.name)),
            Self::Recent {
                status,
                directory: Some(dir),
                ..
            } => {
                format!("Recent · {status} · {}", path_preview(dir, 72))
            }
            Self::Recent { status, .. } => format!("Recent · {status}"),
        }
    }

    fn still_current(&self, host: &str, current: u64, frame: &Snapshot) -> bool {
        let Self::Recent {
            link,
            transport,
            entry,
            text,
            directory: path,
            ..
        } = self
        else {
            return false;
        };
        *transport == current
            && frame.command_for_link(*link).is_some_and(|command| {
                entry.ptr_eq(&Arc::downgrade(command))
                    && command.command.as_deref() == Some(text)
                    && directory(command, host) == *path
            })
    }
}

fn recent(host: &str, transport: u64, frame: &Snapshot) -> Vec<Choice> {
    let mut seen = HashSet::new();
    frame
        .command_history
        .iter()
        .rev()
        .filter_map(|entry| {
            let text = entry.command.as_deref()?;
            if entry.start_token.is_none() || !eligible(text) {
                return None;
            }
            let directory = directory(entry, host);
            if !seen.insert((text, directory.clone())) {
                return None;
            }
            Some(Choice::Recent {
                link: CommandLink {
                    generation: frame.connection_generation,
                    id: entry.id,
                },
                transport,
                entry: Arc::downgrade(entry),
                text: text.to_owned(),
                directory,
                status: command_history::command_status(entry),
            })
        })
        .collect()
}

fn matching(choices: Vec<Choice>, text: &str) -> Vec<Choice> {
    let query = Query::names_and_details(text);
    if query.is_empty() {
        return choices;
    }
    let mut matches: Vec<_> = choices
        .into_iter()
        .filter_map(|choice| {
            let name = match &choice {
                Choice::Saved(entry) => entry.name.as_str(),
                _ => "",
            };
            let rank = query.rank_text_fields(
                [
                    (name, true),
                    (choice.text(), true),
                    (choice.folder().unwrap_or_default(), false),
                ]
                .into_iter(),
            )?;
            Some((rank, choice))
        })
        .collect();
    matches.sort_by_key(|(rank, _)| *rank);
    matches.into_iter().map(|(_, choice)| choice).collect()
}

impl Picker {
    fn apply(
        &self,
        fields: &mut StartupFields,
        choice: &Choice,
        use_directory: bool,
    ) -> Result<(), &'static str> {
        if fields != &self.before || use_directory != self.use_directory {
            return Err("The draft changed. Go back and choose a command again.");
        }
        if use_directory && let Some(dir) = choice.folder() {
            fields.directory = dir.to_owned();
        }
        fields.command = choice.text().to_owned();
        Ok(())
    }
}

impl TerminalApp {
    pub(super) fn startup_command_action(&mut self, id: TabId, token: &Arc<()>, action: Action) {
        if self.tabs.active_id() != Some(id) {
            return;
        }
        let Some(page) = self.workspace_page_mut(id) else {
            return;
        };
        let Some(editor) = &mut page.startup else {
            return;
        };
        if matches!(action, Action::Open) {
            if editor.picker.is_some() || !Arc::ptr_eq(&editor.token, token) {
                return;
            }
            editor.picker = Some(Picker {
                token: Arc::new(()),
                before: editor.fields.borrow().clone(),
                query: String::new(),
                use_directory: false,
            });
            let error = self.reload_saved_commands();
            if let Some(page) = self.workspace_page_mut(id) {
                page.status = error.unwrap_or_default();
            }
            return;
        }
        let Some(picker) = &mut editor.picker else {
            return;
        };
        if !Arc::ptr_eq(&picker.token, token) {
            return;
        }
        match action {
            Action::Open => unreachable!(),
            Action::Cancel => {
                editor.picker = None;
                page.status.clear();
            }
            Action::Search(value) => picker.query = value,
            Action::Directory(set) => picker.use_directory = set,
            Action::Select(choice, with_directory) => {
                let pane = editor.pane;
                let current = match choice.as_ref() {
                    Choice::Saved(entry) => {
                        self.reload_saved_commands().is_none()
                            && self.saved_commands.entries().contains(entry)
                    }
                    Choice::Recent { .. } => {
                        self.startup_login(pane)
                            .is_some_and(|(host, transport, frame)| {
                                choice.still_current(host, transport, &frame)
                            })
                    }
                };
                let Some(page) = self.workspace_page_mut(id) else {
                    return;
                };
                let Some(editor) = &mut page.startup else {
                    return;
                };
                let Some(picker) = &editor.picker else { return };
                if !current {
                    page.status =
                        "This command changed or is no longer available. Choose again.".into();
                    return;
                }
                if let Err(error) =
                    picker.apply(&mut editor.fields.borrow_mut(), &choice, with_directory)
                {
                    page.status = error.into();
                    return;
                }
                editor.picker = None;
                page.status = "Check the full command and directory before applying. Saved workspaces store commands as plain text.".into();
            }
        }
    }

    pub(super) fn startup_command_view(
        &self,
        id: TabId,
        editor: &StartupEditor,
        picker: &Picker,
        status: &str,
        ctx: &ViewContext<Self>,
    ) -> View {
        let choices = self
            .saved_commands
            .entries()
            .iter()
            .filter(|entry| eligible(&entry.text))
            .cloned()
            .map(Choice::Saved)
            .chain(
                self.startup_login(editor.pane)
                    .map(|(host, transport, frame)| recent(host, transport, &frame))
                    .unwrap_or_default(),
            )
            .collect::<Vec<_>>();
        let has_folders = choices.iter().any(|choice| choice.folder().is_some());
        let empty = choices.is_empty();
        let results = matching(choices, &picker.query);
        let count = results.len();
        let request = {
            let token = picker.token.clone();
            move |action| {
                Message::Workspace(WorkspaceAction::StartupCommand(id, token.clone(), action))
            }
        };
        let cancel = request.clone();
        let search = request.clone();
        let directory = if has_folders || picker.use_directory {
            let set = request.clone();
            CheckBox::new()
                .is_checked(picker.use_directory)
                .on_is_checked_changed(ctx.callback(move |value| set(Action::Directory(value))))
                .content("Use recorded directory when available")
        } else {
            View::empty()
        };
        let mut rows = Vec::new();
        for (index, choice) in results.into_iter().enumerate() {
            let preview = path_preview(choice.text(), 116);
            let automation = match &choice {
                Choice::Saved(entry) => {
                    format!("Choose saved command {}", approval_text(&entry.name))
                }
                _ => format!("Choose recent command {preview}"),
            };
            let title = choice.label();
            let select = request.clone();
            let with_directory = picker.use_directory;
            let choice = Arc::new(choice);
            let row = Button::new()
                .style(ButtonStyle::Subtle)
                .automation_name(&automation)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Left)
                .on_click(
                    ctx.callback(move |_| select(Action::Select(choice.clone(), with_directory))),
                )
                .content(
                    StackPanel::new().spacing(2.0).children((
                        TextBlock::new()
                            .font_size(12.0)
                            .text(title)
                            .text_wrapping(TextWrapping::Wrap),
                        TextBlock::new()
                            .text(preview)
                            .text_wrapping(TextWrapping::Wrap),
                    )),
                );
            rows.push(KeyedView::new(index.to_string(), row));
        }
        let hint = if empty {
            "No reusable commands yet. Save a command or run a single line in this pane with shell integration enabled."
        } else if count == 0 {
            "No matching commands."
        } else {
            "Choose a line to edit. Recent commands come from this SSH login and may contain sensitive text."
        };
        Grid::new()
            .max_width(600.0)
            .margin(24.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .row_spacing(10.0)
            .children((
                StackPanel::new().spacing(8.0).children((
                    TextBlock::new()
                        .text(format!("Choose command · {}", editor.destination))
                        .font_size(22.0)
                        .text_wrapping(TextWrapping::Wrap),
                    Grid::new()
                        .columns([GridLength::Auto, GridLength::STAR])
                        .column_spacing(6.0)
                        .children((
                            title_tools::button("Back to startup")
                                .width(32.0)
                                .height(32.0)
                                .on_click(ctx.callback(move |_| cancel(Action::Cancel)))
                                .content(FontIcon::new().glyph("\u{e72b}"))
                                .tooltip_with(title_tools::below("Back to startup")),
                            TextBox::new()
                                .grid_column(1)
                                .automation_name("Search workspace commands")
                                .placeholder_text("Search saved commands, history or directory")
                                .text(&picker.query)
                                .on_text_changed(
                                    ctx.callback(move |value| search(Action::Search(value))),
                                ),
                        )),
                    directory,
                )),
                ScrollViewer::new().grid_row(1).content(
                    StackPanel::new().spacing(6.0).children((
                        TextBlock::new()
                            .text(if status.is_empty() { hint } else { status })
                            .text_wrapping(TextWrapping::Wrap),
                        StackPanel::new().spacing(2.0).keyed_children(rows),
                    )),
                ),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(id: u64, text: &str, path: &str) -> Arc<CompletedCommand> {
        Arc::new(CompletedCommand {
            id,
            start_token: Some(id),
            timing: Default::default(),
            finished_at: std::time::Instant::now(),
            command: Some(text.into()),
            reported_directory: Some(path.into()),
            output: Ok("not part of the search".into()),
            exit_code: Some(0),
        })
    }

    #[test]
    fn history_choices_use_the_latest_run_in_each_folder_and_only_search_input() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let terminal = w11term::terminal::create(TerminalSize::default(), tx);
        let mut frame = Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        let build = |id| command(id, "make test", "file:///srv/build");
        frame.command_history = Arc::new(
            [
                build(1),
                command(2, "make test", "file://host/srv/staging"),
                build(3),
                command(4, "uptime", "file://other/ignored"),
                command(5, "first\nsecond", "file:///"),
                command(6, "echo \u{202e}word", "file:///"),
            ]
            .into(),
        );
        let choices = recent("host", 18, &frame);
        assert_eq!(choices.len(), 3);
        assert_eq!(choices[0].folder(), None);
        assert_eq!(choices[1].folder(), Some("/srv/build"));
        assert!(matches!(&choices[1], Choice::Recent {link, ..} if link.id == 3));
        assert!(matching(choices, "'not\\ part").is_empty());
        let mut selection = matching(recent("host", 18, &frame), "make 'staging");
        assert_eq!(selection.len(), 1);
        let picked = selection.pop().unwrap();
        assert!(picked.still_current("host", 18, &frame));
        assert!(!picked.still_current("other", 18, &frame));
        assert!(!picked.still_current("host", 19, &frame));
        frame.connection_generation += 1;
        assert!(!picked.still_current("host", 18, &frame));
        frame.connection_generation -= 1;
        frame.command_history =
            Arc::new([command(2, "make test", "file://host/srv/staging")].into());
        assert!(!picked.still_current("host", 18, &frame));
    }

    #[test]
    fn choosing_a_directory_requires_opt_in_and_an_unchanged_draft() {
        let mut fields = StartupFields {
            command: "original".into(),
            directory: "/mine".into(),
        };
        let mut picker = Picker {
            before: fields.clone(),
            token: Arc::new(()),
            query: String::new(),
            use_directory: false,
        };
        let item = Choice::Recent {
            link: CommandLink {
                generation: 1,
                id: 2,
            },
            transport: 123,
            entry: Weak::new(),
            text: "tail -f log".into(),
            directory: Some("/recorded".into()),
            status: String::new(),
        };
        assert!(picker.apply(&mut fields, &item, true).is_err());
        picker.apply(&mut fields, &item, false).unwrap();
        assert_eq!(fields.command, "tail -f log");
        assert_eq!(fields.directory, "/mine");
        picker.use_directory = true;
        assert!(picker.apply(&mut fields, &item, true).is_err());
        fields = picker.before.clone();
        picker.apply(&mut fields, &item, true).unwrap();
        assert_eq!(fields.directory, "/recorded");
    }
}
