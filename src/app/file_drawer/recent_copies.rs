use super::*;
use vscode::{
    Catalog,
    recent::{self, Files, LocalTarget},
};

#[derive(Clone)]
pub enum Action {
    Show,
    Close(Arc<()>),
    Listed(Arc<()>, Result<Arc<Files>, String>),
    Open(Arc<()>, String),
    BrowseLocal(Arc<()>, String),
    BackToFiles(Arc<()>),
    UseLocal(Arc<()>, PathBuf, LocalWork),
    LocalReady(Arc<()>, Result<LocalUpdate, String>),
}

#[derive(Clone, Copy)]
pub enum LocalWork {
    Open,
    Save,
}

#[derive(Clone)]
pub enum LocalUpdate {
    Listed(Arc<Catalog>),
    Opened,
    Saved(PathBuf),
    Cancelled,
}

struct LocalCopies {
    ticket: Arc<()>,
    remote: String,
    target: Arc<LocalTarget>,
    catalog: Option<Arc<Catalog>>,
}

pub(super) struct Panel {
    ticket: Arc<()>,
    files: Option<Result<Arc<Files>, String>>,
    opening: bool,
    status: String,
    local: Option<LocalCopies>,
}

pub(super) struct Open {
    ticket: Arc<()>,
    generation: u64,
    path: String,
}

impl Panel {
    pub(super) fn dialog(
        &self,
        pane: u64,
        generation: u64,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let message =
            move |action| Message::Files(FileAction::RecentCopies(pane, generation, action));
        let mut rows = Vec::new();
        if let Some(local) = &self.local {
            rows = local.rows(self.opening, message, context);
        } else {
            self.file_rows(&mut rows, message, context);
        }
        let mut content = Vec::new();
        if !self.status.is_empty() {
            content.push(KeyedView::new(
                "status",
                TextBlock::new()
                    .text(&self.status)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        content.push(KeyedView::new(
            "paths",
            ScrollViewer::new()
                .max_height(330.0)
                .content(StackPanel::new().spacing(4.0).keyed_children(rows)),
        ));
        let ticket = self.ticket.clone();
        ContentDialog::new()
            .title("Files with saved VS Code copies")
            .close_button_text("Close saved copies")
            .is_open(true)
            .on_closed(context.callback(move |_| message(Action::Close(ticket.clone()))))
            .content(
                StackPanel::new()
                    .min_width(300.0)
                    .spacing(6.0)
                    .keyed_children(content),
            )
    }

    fn file_rows(
        &self,
        rows: &mut Vec<KeyedView>,
        message: impl Fn(Action) -> Message + Copy + 'static,
        context: &ViewContext<TerminalApp>,
    ) {
        match &self.files {
            None => rows.push(KeyedView::new(
                "loading",
                TextBlock::new().text("Finding saved copies…"),
            )),
            Some(Err(error)) => rows.push(KeyedView::new(
                "error",
                TextBlock::new()
                    .text(error)
                    .text_wrapping(TextWrapping::Wrap),
            )),
            Some(Ok(files)) => {
                if files.paths.is_empty() {
                    rows.push(KeyedView::new(
                        "empty",
                        TextBlock::new().text("No saved copies for this SSH connection."),
                    ));
                }
                rows.extend(files.paths.iter().map(|(path, time)| {
                    let browse = Action::BrowseLocal(self.ticket.clone(), path.clone());
                    let path = path.clone();
                    let ticket = self.ticket.clone();
                    let label = format!("Open saved copies for {path}");
                    let local_label = format!("Browse local copies of {path}");
                    let mut details = vec![KeyedView::new(
                        "path",
                        TextBlock::new()
                            .text(&path)
                            .text_wrapping(TextWrapping::Wrap),
                    )];
                    if let Some(time) = time {
                        details.push(KeyedView::new(
                            "modified",
                            TextBlock::new().font_size(12.0).text(
                                chrono::DateTime::<chrono::Local>::from(*time)
                                    .format("%Y-%m-%d %H:%M %:z")
                                    .to_string(),
                            ),
                        ));
                    }
                    KeyedView::new(
                        label.as_str(),
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto])
                            .children((
                                Button::new()
                                    .automation_name(&label)
                                    .horizontal_alignment(HorizontalAlignment::Stretch)
                                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                                    .is_enabled(!self.opening)
                                    .on_click(context.callback(move |_| {
                                        message(Action::Open(ticket.clone(), path.clone()))
                                    }))
                                    .content(
                                        StackPanel::new().spacing(2.0).keyed_children(details),
                                    ),
                                Border::new()
                                    .grid_column(1)
                                    .padding(Thickness::new(6.0, 0.0, 0.0, 0.0))
                                    .content(
                                        Button::new()
                                            .automation_name(&local_label)
                                            .is_enabled(!self.opening)
                                            .on_click(
                                                context.callback(move |_| message(browse.clone())),
                                            )
                                            .content("Local copies…"),
                                    ),
                            )),
                    )
                }));
                if files.limited {
                    rows.push(KeyedView::new(
                        "limit",
                        TextBlock::new()
                            .text("Use Recover VS Code copy from the file editor for other copies.")
                            .text_wrapping(TextWrapping::Wrap),
                    ));
                }
            }
        }
    }

    fn can_open_file(&self, ticket: &Arc<()>, path: &str) -> bool {
        Arc::ptr_eq(&self.ticket, ticket)
            && !self.opening
            && self.local.is_none()
            && self
                .files
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .is_some_and(|files| files.paths.iter().any(|(saved, _)| saved == path))
    }
}

impl LocalCopies {
    fn rows(
        &self,
        opening: bool,
        message: impl Fn(Action) -> Message + Copy + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let ticket = self.ticket.clone();
        let mut rows = vec![
            KeyedView::new(
                "back",
                Button::new()
                    .is_enabled(!opening)
                    .on_click(
                        context.callback(move |_| message(Action::BackToFiles(ticket.clone()))),
                    )
                    .content("Back to saved files"),
            ),
            KeyedView::new(
                "remote-path",
                TextBlock::new()
                    .text(&self.remote)
                    .text_wrapping(TextWrapping::Wrap),
            ),
        ];
        if let Some(catalog) = &self.catalog {
            if catalog.copies.is_empty() {
                rows.push(KeyedView::new(
                    "empty",
                    TextBlock::new().text("No registered local copies are available."),
                ));
            }
            for copy in &catalog.copies {
                let open =
                    Action::UseLocal(self.ticket.clone(), copy.path.clone(), LocalWork::Open);
                let save =
                    Action::UseLocal(self.ticket.clone(), copy.path.clone(), LocalWork::Save);
                let name = format!("Open local copy {} in VS Code", copy.path.display());
                let save_name = format!("Save local copy {} as", copy.path.display());
                rows.push(KeyedView::new(
                    name.as_str(),
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .children((
                            Button::new()
                                .automation_name(&name)
                                .horizontal_alignment(HorizontalAlignment::Stretch)
                                .is_enabled(!opening)
                                .on_click(context.callback(move |_| message(open.clone())))
                                .content(format!("{} · Open in VS Code", copy.label)),
                            Border::new()
                                .grid_column(1)
                                .padding(Thickness::new(6.0, 0.0, 0.0, 0.0))
                                .content(
                                    Button::new()
                                        .automation_name(&save_name)
                                        .is_enabled(!opening)
                                        .on_click(context.callback(move |_| message(save.clone())))
                                        .content("Save as…"),
                                ),
                        )),
                ));
            }
            if catalog.limited {
                rows.push(KeyedView::new(
                    "limit",
                    TextBlock::new().text("Additional local copies are omitted."),
                ));
            }
        }
        rows
    }
}

impl FileDrawer {
    pub(super) fn can_browse_recent_copies(&self) -> bool {
        self.open && self.generation != 0 && self.editor.is_none() && !self.busy()
    }

    pub(super) fn recent_copies_action(
        &mut self,
        pane: u64,
        action: Action,
        session: &Session,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        match action {
            Action::Show if self.can_browse_recent_copies() => {
                let generation = self.generation;
                let connection = session
                    .ssh_connection_at(generation)
                    .context("The SSH connection changed")?;
                let peer = BookmarkPeer::from_connection(&connection);
                self.end_filter_edit();
                let ticket = Arc::new(());
                self.recent_copies = Some(Panel {
                    ticket: ticket.clone(),
                    files: None,
                    opening: false,
                    status: String::new(),
                    local: None,
                });
                let rejected = Message::Files(FileAction::RecentCopies(
                    pane,
                    generation,
                    Action::Listed(
                        ticket.clone(),
                        Err("The working-copy reader is unavailable".into()),
                    ),
                ));
                context.spawn_background_with_rejection(
                    move |_| {
                        let files = w11term::keys::data_dir()
                            .and_then(|data| recent::list(&data, &peer))
                            .map(Arc::new)
                            .map_err(|error| format!("{error:#}"));
                        Message::Files(FileAction::RecentCopies(
                            pane,
                            generation,
                            Action::Listed(ticket, files),
                        ))
                    },
                    rejected,
                );
            }
            Action::Show => {}
            Action::Close(ticket) => {
                if self
                    .recent_copies
                    .as_ref()
                    .is_some_and(|panel| Arc::ptr_eq(&panel.ticket, &ticket))
                {
                    self.recent_copies = None;
                }
            }
            Action::Listed(ticket, result) => {
                if let Some(panel) = self
                    .recent_copies
                    .as_mut()
                    .filter(|panel| Arc::ptr_eq(&panel.ticket, &ticket))
                {
                    panel.files = Some(result);
                }
            }
            Action::BrowseLocal(ticket, path) => {
                let Some(panel) = self
                    .recent_copies
                    .as_mut()
                    .filter(|p| p.can_open_file(&ticket, &path))
                else {
                    return Ok(());
                };
                let generation = self.generation;
                let connection = session
                    .ssh_connection_at(generation)
                    .context("The SSH connection changed")?;
                let peer = BookmarkPeer::from_connection(&connection);
                let target = Arc::new(LocalTarget::new(&w11term::keys::data_dir()?, &peer, &path)?);
                let ticket = Arc::new(());
                panel.opening = true;
                panel.status = "Finding local copies…".into();
                panel.local = Some(LocalCopies {
                    ticket: ticket.clone(),
                    remote: path,
                    target: target.clone(),
                    catalog: None,
                });
                queue_local(pane, generation, ticket, context, move || {
                    target
                        .catalog()
                        .map(|catalog| LocalUpdate::Listed(Arc::new(catalog)))
                });
            }
            Action::BackToFiles(ticket) => {
                if let Some(panel) = self.recent_copies.as_mut().filter(|panel| {
                    !panel.opening
                        && panel
                            .local
                            .as_ref()
                            .is_some_and(|local| Arc::ptr_eq(&local.ticket, &ticket))
                }) {
                    panel.local = None;
                    panel.status.clear();
                }
            }
            Action::UseLocal(ticket, copy, work) => {
                let Some(panel) = self.recent_copies.as_mut().filter(|panel| !panel.opening) else {
                    return Ok(());
                };
                let Some(local) = panel.local.as_ref().filter(|local| {
                    Arc::ptr_eq(&local.ticket, &ticket)
                        && local.catalog.as_ref().is_some_and(|catalog| {
                            catalog.copies.iter().any(|entry| entry.path == copy)
                        })
                }) else {
                    return Ok(());
                };
                let target = local.target.clone();
                let owner = crate::input::window().map(|window| window.0 as usize);
                panel.opening = true;
                panel.status = match work {
                    LocalWork::Open => "Opening the local copy…",
                    LocalWork::Save => "Saving the local copy…",
                }
                .into();
                queue_local(pane, self.generation, ticket, context, move || match work {
                    LocalWork::Open => target.reopen(copy).map(|()| LocalUpdate::Opened),
                    LocalWork::Save => {
                        let owner = owner.context("Window is not ready")?;
                        let saved = target.save_copy(&copy, owner)?;
                        Ok(saved.map_or(LocalUpdate::Cancelled, LocalUpdate::Saved))
                    }
                });
            }
            Action::LocalReady(ticket, result) => {
                let Some(panel) = &mut self.recent_copies else {
                    return Ok(());
                };
                let Some(local) = panel
                    .local
                    .as_mut()
                    .filter(|local| Arc::ptr_eq(&local.ticket, &ticket))
                else {
                    return Ok(());
                };
                panel.opening = false;
                match result {
                    Ok(LocalUpdate::Listed(catalog)) => {
                        local.catalog = Some(catalog);
                        panel.status.clear();
                    }
                    Ok(LocalUpdate::Opened) => {
                        panel.status = "Opened the local copy in VS Code.".into()
                    }
                    Ok(LocalUpdate::Saved(path)) => {
                        panel.status = format!("Saved local copy to {}", path.display());
                    }
                    Ok(LocalUpdate::Cancelled) => panel.status.clear(),
                    Err(error) => panel.status = error,
                }
            }
            Action::Open(ticket, path) => {
                let Some(panel) = self
                    .recent_copies
                    .as_mut()
                    .filter(|panel| panel.can_open_file(&ticket, &path))
                else {
                    return Ok(());
                };
                if self.pending.is_some() || self.parsing || self.editor.is_some() {
                    return Ok(());
                }
                panel.opening = true;
                panel.status = "Reading the current remote file…".into();
                let request = Open {
                    ticket,
                    path: path.clone(),
                    generation: self.generation,
                };
                if let Err(error) = self.job(
                    pane,
                    session,
                    Operation::PreviewText { path },
                    Step::OpenRecentCopy(request),
                    context,
                ) && let Some(panel) = &mut self.recent_copies
                {
                    panel.opening = false;
                    panel.status = format!("{error:#}");
                }
            }
        }
        Ok(())
    }

    pub(super) fn finish_recent_copy(
        &mut self,
        pane: u64,
        session: &Session,
        request: Open,
        result: Result<Value, String>,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(panel) = self.recent_copies.as_mut().filter(|panel| {
            self.generation == request.generation && Arc::ptr_eq(&panel.ticket, &request.ticket)
        }) else {
            return;
        };
        if let (Ok(reply), Some((parent, name))) =
            (&result, recent::split_remote_file(&request.path))
            && let Some(text) = reply["text"].as_str()
            && self.editor.is_none()
        {
            self.recent_copies = None;
            self.open_editor(parent.into(), name.into(), Some(text.into()));
            self.start_editor_work(
                pane,
                self.dialog_serial,
                editor::Action::RecoverCode,
                session,
                context,
            );
            return;
        }
        panel.opening = false;
        panel.status = result
            .err()
            .unwrap_or_else(|| "Could not open the saved file in the editor".into());
    }
}

fn queue_local(
    pane: u64,
    generation: u64,
    ticket: Arc<()>,
    context: &ComponentContext<TerminalApp>,
    work: impl FnOnce() -> Result<LocalUpdate> + Send + 'static,
) {
    let result = move |ticket, update| {
        Message::Files(FileAction::RecentCopies(
            pane,
            generation,
            Action::LocalReady(ticket, update),
        ))
    };
    let rejected = result(
        ticket.clone(),
        Err("The working-copy reader is unavailable".into()),
    );
    context.spawn_background_with_rejection(
        move |_| result(ticket, work().map_err(|error| format!("{error:#}"))),
        rejected,
    );
}
