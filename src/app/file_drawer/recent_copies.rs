use super::*;
use command_palette::query::Query;
use vscode::{
    Catalog,
    recent::{self, Files, LocalReview, LocalTarget},
};

#[derive(Clone)]
pub enum Action {
    Show,
    Close(Arc<()>),
    Listed(Arc<()>, Result<Arc<Files>, String>),
    Filter(Arc<()>, String),
    SelectFile(Arc<()>, String, Option<usize>),
    Open(Arc<()>, String),
    BrowseLocal(Arc<()>, String),
    BackFromLocal(Arc<()>),
    UseLocal(Arc<()>, PathBuf, LocalWork),
    LocalReady(Arc<()>, Result<LocalUpdate, String>),
    Restore(Arc<()>, Arc<LocalReview>),
}

#[derive(Clone, Copy)]
pub enum LocalWork {
    Review,
    Open,
    Save,
}

#[derive(Clone)]
pub enum LocalUpdate {
    Listed(Arc<Catalog>),
    Reviewed(Arc<LocalReview>),
    Opened,
    Saved(PathBuf),
    Cancelled,
}

struct LocalCopies {
    ticket: Arc<()>,
    remote: String,
    target: Arc<LocalTarget>,
    catalog: Option<Arc<Catalog>>,
    selected: Option<LocalSelection>,
}

struct LocalSelection {
    path: PathBuf,
    label: String,
    review: Option<Arc<LocalReview>>,
}

pub(super) struct Panel {
    ticket: Arc<()>,
    files: Option<Result<Arc<Files>, String>>,
    query: String,
    hits: SearchHits,
    selected_file: Option<usize>,
    opening: bool,
    status: String,
    local: Option<LocalCopies>,
}

const MAX_VISIBLE_FILES: usize = 64;

#[derive(Default)]
struct SearchHits {
    indices: Vec<usize>,
    total: usize,
}

fn search_paths(files: &Files, query: &str) -> SearchHits {
    let pattern = Query::names_and_details(query);
    if pattern.is_empty() {
        return SearchHits {
            indices: (0..files.paths.len().min(MAX_VISIBLE_FILES)).collect(),
            total: files.paths.len(),
        };
    }
    let mut ranked: Vec<_> = files
        .paths
        .iter()
        .enumerate()
        .filter_map(|(index, (path, _))| {
            let name = path.rsplit('/').next().unwrap_or(path);
            let rank = pattern.rank(name, &name.to_lowercase(), &path.to_lowercase())?;
            Some((rank, index))
        })
        .collect();
    ranked.sort_unstable();
    SearchHits {
        total: ranked.len(),
        indices: ranked
            .into_iter()
            .take(MAX_VISIBLE_FILES)
            .map(|(_, index)| index)
            .collect(),
    }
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
        if self.local.is_none() {
            let ticket = self.ticket.clone();
            content.push(KeyedView::new(
                "filter",
                TextBox::new()
                    .automation_name("Filter saved file paths")
                    .placeholder_text("Filter saved file paths")
                    .is_enabled(!self.opening)
                    .on_text_changed(
                        context
                            .callback(move |query| message(Action::Filter(ticket.clone(), query))),
                    )
                    .text(&self.query),
            ));
        }
        if !self.status.is_empty() {
            content.push(KeyedView::new(
                "status",
                TextBlock::new()
                    .automation_id("sftp-saved-copy-status")
                    .text(&self.status)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        let paths = StackPanel::new().spacing(6.0).keyed_children(rows);
        content.push(KeyedView::new(
            "paths",
            if self.local.is_some() {
                ScrollViewer::new().max_height(330.0).content(paths)
            } else {
                paths
            },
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
                } else if self.hits.total == 0 {
                    rows.push(KeyedView::new(
                        "no-matches",
                        TextBlock::new().text("No matching saved files."),
                    ));
                }
                if !self.hits.indices.is_empty() {
                    let ticket = self.ticket.clone();
                    let query = self.query.clone();
                    rows.push(KeyedView::new(
                        format!("file-list-{}", self.query),
                        ListView::new()
                            .automation_name("Saved file paths")
                            .selection_mode(ListViewSelectionMode::Single)
                            .max_height(250.0)
                            .selected_index(self.selected_file)
                            .on_selection_changed(context.callback(move |index| {
                                message(Action::SelectFile(ticket.clone(), query.clone(), index))
                            }))
                            .collection_slot(
                                ListViewSlot::Items,
                                self.hits.indices.iter().map(|&index| {
                                    let (path, time) = &files.paths[index];
                                    let details = StackPanel::new().spacing(2.0).children((
                                        TextBlock::new()
                                            .text(path)
                                            .text_wrapping(TextWrapping::Wrap),
                                        time.map_or_else(View::empty, |time| {
                                            TextBlock::new()
                                                .font_size(12.0)
                                                .text(
                                                    chrono::DateTime::<chrono::Local>::from(time)
                                                        .format("%Y-%m-%d %H:%M %:z")
                                                        .to_string(),
                                                )
                                                .into()
                                        }),
                                    ));
                                    KeyedView::new(
                                        path.as_str(),
                                        ListViewItem::new().automation_name(path).content(details),
                                    )
                                }),
                            ),
                    ));
                    let button = |label: &str, action: fn(Arc<()>, String) -> Action| {
                        let action = self
                            .selected_path(files)
                            .map(|path| action(self.ticket.clone(), path.to_owned()));
                        Button::new()
                            .is_enabled(action.is_some() && !self.opening)
                            .on_click(context.callback(move |_| {
                                action.clone().map_or(Message::ControlIdle, message)
                            }))
                            .content(label)
                    };
                    rows.push(KeyedView::new(
                        "file-actions",
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(6.0)
                            .children((
                                button("Local copies…", Action::BrowseLocal),
                                button("Open remote file…", Action::Open),
                            )),
                    ));
                }
                if self.hits.total > self.hits.indices.len() {
                    rows.push(KeyedView::new(
                        "visible-count",
                        TextBlock::new()
                            .text(format!(
                                "Showing {} of {} paths. Refine the filter to see more.",
                                self.hits.indices.len(),
                                self.hits.total
                            ))
                            .text_wrapping(TextWrapping::Wrap),
                    ));
                }
                if files.scan_limited {
                    rows.push(KeyedView::new(
                        "limit",
                        TextBlock::new()
                            .text("The saved-copy scan reached its limit. For additional copies, use Recover VS Code copy from the file editor.")
                            .text_wrapping(TextWrapping::Wrap),
                    ));
                }
            }
        }
    }

    fn selected_path<'a>(&self, files: &'a Files) -> Option<&'a str> {
        let index = *self.hits.indices.get(self.selected_file?)?;
        Some(&files.paths[index].0)
    }

    fn set_hits(&mut self, hits: SearchHits) {
        self.selected_file = (!hits.indices.is_empty()).then_some(0);
        self.hits = hits;
    }

    fn can_open_file(&self, ticket: &Arc<()>, path: &str) -> bool {
        Arc::ptr_eq(&self.ticket, ticket)
            && !self.opening
            && self.local.is_none()
            && self
                .files
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|files| self.selected_path(files))
                == Some(path)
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
        let back = if self.selected.is_some() {
            "Back to local copies"
        } else {
            "Back to saved files"
        };
        let mut rows = vec![
            KeyedView::new(
                "back",
                Button::new()
                    .is_enabled(!opening)
                    .on_click(
                        context.callback(move |_| message(Action::BackFromLocal(ticket.clone()))),
                    )
                    .content(back),
            ),
            KeyedView::new(
                "remote-path",
                TextBlock::new()
                    .text(&self.remote)
                    .text_wrapping(TextWrapping::Wrap),
            ),
        ];
        if let Some(selected) = &self.selected {
            let open =
                Action::UseLocal(self.ticket.clone(), selected.path.clone(), LocalWork::Open);
            let save =
                Action::UseLocal(self.ticket.clone(), selected.path.clone(), LocalWork::Save);
            let restore = selected.review.as_ref().map_or_else(View::empty, |review| {
                let action = Action::Restore(self.ticket.clone(), review.clone());
                Button::new()
                    .is_enabled(!opening)
                    .on_click(context.callback(move |_| message(action.clone())))
                    .content("Restore to SSH…")
            });
            rows.push(KeyedView::new(
                "version",
                TextBlock::new().text(&selected.label),
            ));
            rows.push(KeyedView::new(
                "local-options",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        Button::new()
                            .automation_name(format!(
                                "Open local copy {} in VS Code",
                                selected.path.display()
                            ))
                            .is_enabled(!opening)
                            .on_click(context.callback(move |_| message(open.clone())))
                            .content("Open in VS Code"),
                        Button::new()
                            .automation_name(format!(
                                "Save local copy {} as",
                                selected.path.display()
                            ))
                            .is_enabled(!opening)
                            .on_click(context.callback(move |_| message(save.clone())))
                            .content("Save as…"),
                        restore,
                    )),
            ));
            if let Some(review) = &selected.review {
                rows.push(KeyedView::new(
                    "review-label",
                    TextBlock::new().text("Changes from the original SSH file"),
                ));
                rows.push(KeyedView::new(
                    "difference",
                    match &review.difference {
                        Ok(difference) if difference.changes.is_empty() => TextBlock::new()
                            .text("This copy matches its saved original.")
                            .into(),
                        Ok(difference) => vscode::difference_view(
                            difference,
                            "Local working-copy differences",
                            TextWrapping::Wrap,
                        ),
                        Err(error) => TextBlock::new()
                            .text(error)
                            .text_wrapping(TextWrapping::Wrap)
                            .into(),
                    },
                ));
            }
            return rows;
        }
        if let Some(catalog) = &self.catalog {
            if catalog.copies.is_empty() {
                rows.push(KeyedView::new(
                    "empty",
                    TextBlock::new().text("No registered local copies are available."),
                ));
            }
            for copy in &catalog.copies {
                let review =
                    Action::UseLocal(self.ticket.clone(), copy.path.clone(), LocalWork::Review);
                let name = format!("Review local copy {}", copy.path.display());
                rows.push(KeyedView::new(
                    name.as_str(),
                    Button::new()
                        .automation_name(&name)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .is_enabled(!opening)
                        .on_click(context.callback(move |_| message(review.clone())))
                        .content(copy.label.clone()),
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
    pub(super) fn can_show_recent_copies(&self) -> bool {
        self.editor.is_none() && self.can_reveal_path()
    }

    pub(super) fn can_browse_recent_copies(&self) -> bool {
        self.open && self.generation != 0 && self.can_show_recent_copies()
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
                    query: String::new(),
                    hits: SearchHits::default(),
                    selected_file: None,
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
                    panel.set_hits(result.as_ref().map_or_else(
                        |_| SearchHits::default(),
                        |files| search_paths(files, &panel.query),
                    ));
                    panel.files = Some(result);
                }
            }
            Action::Filter(ticket, query) => {
                if let Some(panel) = self.recent_copies.as_mut().filter(|panel| {
                    Arc::ptr_eq(&panel.ticket, &ticket)
                        && panel.local.is_none()
                        && !panel.opening
                        && panel.query != query
                }) {
                    if let Some(Ok(files)) = &panel.files {
                        panel.set_hits(search_paths(files, &query));
                    }
                    panel.query = query;
                    panel.status.clear();
                }
            }
            Action::SelectFile(ticket, query, index) => {
                if let Some(panel) = self.recent_copies.as_mut().filter(|panel| {
                    Arc::ptr_eq(&panel.ticket, &ticket)
                        && panel.local.is_none()
                        && panel.query == query
                        && panel.selected_file != index
                        && index.is_none_or(|index| index < panel.hits.indices.len())
                }) {
                    panel.selected_file = index;
                    if !panel.opening {
                        panel.status.clear();
                    }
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
                    selected: None,
                });
                queue_local(pane, generation, ticket, context, move || {
                    target
                        .catalog()
                        .map(|catalog| LocalUpdate::Listed(Arc::new(catalog)))
                });
            }
            Action::BackFromLocal(ticket) => {
                if let Some(panel) = self.recent_copies.as_mut().filter(|panel| !panel.opening)
                    && let Some(local) = panel
                        .local
                        .as_mut()
                        .filter(|local| Arc::ptr_eq(&local.ticket, &ticket))
                {
                    if local.selected.take().is_none() {
                        panel.local = None;
                    }
                    panel.status.clear();
                }
            }
            Action::UseLocal(ticket, copy, work) => {
                let Some(panel) = self.recent_copies.as_mut().filter(|panel| !panel.opening) else {
                    return Ok(());
                };
                let Some(local) = panel
                    .local
                    .as_mut()
                    .filter(|local| Arc::ptr_eq(&local.ticket, &ticket))
                else {
                    return Ok(());
                };
                match work {
                    LocalWork::Review if local.selected.is_none() => {
                        let Some(entry) = local.catalog.as_ref().and_then(|catalog| {
                            catalog.copies.iter().find(|entry| entry.path == copy)
                        }) else {
                            return Ok(());
                        };
                        local.selected = Some(LocalSelection {
                            path: copy.clone(),
                            label: entry.label.clone(),
                            review: None,
                        });
                    }
                    LocalWork::Open | LocalWork::Save
                        if local
                            .selected
                            .as_ref()
                            .is_some_and(|selected| selected.path == copy) => {}
                    _ => return Ok(()),
                }
                let target = local.target.clone();
                let owner = crate::input::window().map(|window| window.0 as usize);
                panel.opening = true;
                panel.status = match work {
                    LocalWork::Review => "Comparing the saved version…",
                    LocalWork::Open => "Opening the local copy…",
                    LocalWork::Save => "Saving the local copy…",
                }
                .into();
                queue_local(pane, self.generation, ticket, context, move || match work {
                    LocalWork::Review => target
                        .review(&copy)
                        .map(|review| LocalUpdate::Reviewed(Arc::new(review)))
                        .context("Could not read this saved copy"),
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
                    Ok(LocalUpdate::Reviewed(review)) => {
                        if let Some(selected) = &mut local.selected {
                            selected.review = Some(review);
                        }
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
            Action::Restore(ticket, review) => {
                let Some(panel) = self.recent_copies.as_mut().filter(|panel| !panel.opening) else {
                    return Ok(());
                };
                let Some(local) = panel.local.as_ref().filter(|local| {
                    Arc::ptr_eq(&local.ticket, &ticket)
                        && local
                            .selected
                            .as_ref()
                            .and_then(|selected| selected.review.as_ref())
                            .is_some_and(|selected| Arc::ptr_eq(selected, &review))
                }) else {
                    return Ok(());
                };
                if self.pending.is_some()
                    || self.parsing
                    || self.editor.is_some()
                    || session.ssh_connection_at(self.generation).is_none()
                {
                    panel.status =
                        "The SSH editor is unavailable. Reopen the file list to try again.".into();
                    return Ok(());
                }
                let (parent, _) = recent::split_remote_file(&local.remote)
                    .context("The saved remote path is unavailable")?;
                let parent = parent.to_owned();
                self.recent_copies = None;
                self.show_entry_dialog(self.directory.clone(), EditAction::RestoreCopy(review));
                self.dialog.as_mut().unwrap().name = parent;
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

impl TerminalApp {
    pub(in crate::app) fn sftp_saved_copy_origin(&self) -> Option<clipboard_paste::Origin> {
        let (tab, origin) = self.sftp_folder_context()?;
        tab.files.can_show_recent_copies().then_some(origin)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_entry_can_open_a_closed_drawer_and_preserves_a_stashed_editor() {
        let mut files = FileDrawer::default();
        assert!(files.can_show_recent_copies());
        assert!(!files.can_browse_recent_copies());
        files.open_recovered_editor("/work".into(), "draft");
        files.editor_action(files.dialog_serial, editor::Action::Close);
        assert!(!files.busy());
        assert!(!files.can_show_recent_copies());
    }

    #[test]
    fn filter_searches_past_the_first_page_and_preserves_remote_spelling() {
        let mut files = Files {
            paths: (0..70)
                .map(|index| (format!("/var/current/report-{index}.txt"), None))
                .collect(),
            scan_limited: false,
        };
        let original = "/etc/production/deploy [雪].sh";
        files.paths.push(("/etc/archive/deploy.sh".into(), None));
        files.paths.push((original.into(), None));

        let default = search_paths(&files, "");
        assert_eq!(default.total, 72);
        assert_eq!(default.indices, (0..MAX_VISIBLE_FILES).collect::<Vec<_>>());

        let matches = search_paths(&files, "^/etc dply !archive");
        assert_eq!(matches.total, 1);
        assert_eq!(files.paths[matches.indices[0]].0, original);
        assert_eq!(search_paths(&files, "雪").indices, matches.indices);
        assert_eq!(search_paths(&files, "^/tmp").total, 0);
    }
}
