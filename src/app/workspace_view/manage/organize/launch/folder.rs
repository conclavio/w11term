use super::*;

impl TerminalApp {
    pub(in crate::app::workspace_view) fn browse_workspace_folder(
        &mut self,
        id: TabId,
        ticket: Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(id) || !self.can_open_window_dialog() {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|hwnd| hwnd.0 as usize) else {
            return;
        };
        let Some(page) = self.workspace_page_mut(id) else {
            return;
        };
        let draft = match &mut page.editor {
            Some(Panel::Saved(editor)) => {
                let Mode::Organize(draft) = &mut editor.mode else {
                    return;
                };
                draft
            }
            Some(Panel::New(creation)) => {
                let Some(draft) = creation.draft_mut() else {
                    return;
                };
                draft
            }
            None => return,
        };
        if !Arc::ptr_eq(&draft.ticket, &ticket) {
            return;
        }
        let Some(form) = draft.panes.as_mut().and_then(|m| m.launch.as_mut()) else {
            return;
        };
        let Kind::Local(local) = &form.kind else {
            return;
        };
        if form.picking.is_some() {
            return;
        }
        let original = local.directory.clone();
        let initial = SavedSource::local_working_directory(&original)
            .ok()
            .flatten()
            .map(Path::to_owned);
        let token = Arc::new(());
        form.picking = Some(token.clone());
        page.status.clear();
        let finish = move |result| {
            Message::Workspace(WorkspaceAction::Manage(
                id,
                Action::EditTabs(Command(
                    ticket.clone(),
                    Edit::Launch(Event::Picked(token.clone(), original.clone(), result)),
                )),
            ))
        };
        let rejected = finish(Err("The folder picker is unavailable.".into()));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = file_picker::pick_paths_from_folder(
                    owner,
                    file_picker::Purpose::LocalProfileFolder,
                    initial,
                )
                .and_then(|mut paths| {
                    paths
                        .pop()
                        .map(|path| {
                            path.into_os_string().into_string().map_err(|_| {
                                anyhow::anyhow!(
                                    "The selected folder cannot be represented as text."
                                )
                            })
                        })
                        .transpose()
                });
                finish(result.map_err(|error| format!("{error:#}")))
            },
            rejected,
        );
    }
}

impl Form {
    pub(super) fn picked(
        &mut self,
        token: &Arc<()>,
        original: String,
        result: Result<Option<String>, String>,
    ) -> anyhow::Result<Outcome> {
        if self
            .picking
            .take_if(|current| Arc::ptr_eq(token, current))
            .is_none()
        {
            return Ok(Outcome::Ignored);
        }
        let Kind::Local(local) = &mut self.kind else {
            return Ok(Outcome::Ignored);
        };
        if let Some(path) = result.map_err(anyhow::Error::msg)? {
            anyhow::ensure!(
                original == local.directory,
                "The directory changed. Choose the folder again."
            );
            local.directory = path;
        }
        Ok(Outcome::Changed)
    }

    pub(super) fn local_view(
        &self,
        id: TabId,
        ticket: Arc<()>,
        local: &LocalDraft,
        status: &str,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let browse = ticket.clone();
        let send = move |event| {
            Message::Workspace(WorkspaceAction::Manage(
                id,
                Action::EditTabs(Command(ticket.clone(), Edit::Launch(event))),
            ))
        };
        let click = |event: Event| {
            let dispatch = send.clone();
            context.callback(move |_| dispatch(event.clone()))
        };
        let edit = send.clone();
        let idle = self.picking.is_none();
        let error = local.error();
        let valid = idle && error.is_none() && local.changed();
        let hint = if !status.is_empty() {
            review::visible_text(status)
        } else {
            error.unwrap_or_else(|| "Choose a Windows folder or leave it blank for the default. This changes only the saved pane.".into())
        };
        ScrollViewer::new().content(
            StackPanel::new()
                .spacing(12.0)
                .margin(24.0)
                .max_width(610.0)
                .horizontal_alignment(HorizontalAlignment::Left)
                .children((
                    TextBlock::new().font_size(24.0).text("Local pane startup"),
                    TextBlock::new()
                        .text(local.description())
                        .text_wrapping(TextWrapping::Wrap),
                    TextBlock::new().text("Local starting directory"),
                    Grid::new()
                        .column_spacing(8.0)
                        .columns([GridLength::STAR, GridLength::Auto])
                        .children((
                            TextBox::new()
                                .automation_name("Local starting directory")
                                .placeholder_text(r"C:\Projects")
                                .is_enabled(idle)
                                .text(&local.directory)
                                .on_text_changed(
                                    self.directory_changed
                                        .get_or_init(|| {
                                            context.callback(move |value| {
                                                edit(Event::Directory(value))
                                            })
                                        })
                                        .clone(),
                                ),
                            Button::new()
                                .grid_column(1)
                                .automation_name("Browse for workspace folder")
                                .is_enabled(idle)
                                .on_click(context.callback(move |_| {
                                    Message::Workspace(WorkspaceAction::BrowsePaneFolder(
                                        id,
                                        browse.clone(),
                                    ))
                                }))
                                .content("Browse…"),
                        )),
                    TextBlock::new()
                        .text(hint)
                        .text_wrapping(TextWrapping::Wrap),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .style(ButtonStyle::Accent)
                                .is_enabled(valid)
                                .on_click(click(Event::Apply))
                                .content("Apply startup"),
                            Button::new()
                                .is_enabled(idle)
                                .on_click(click(Event::Cancel))
                                .content("Cancel"),
                            Button::new()
                                .style(ButtonStyle::Subtle)
                                .is_enabled(idle && !local.directory.is_empty())
                                .on_click(click(Event::Clear))
                                .content("Clear directory"),
                        )),
                )),
        )
    }
}
