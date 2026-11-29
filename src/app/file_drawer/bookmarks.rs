use super::*;
use command_palette::{CommandId, Row, query::Query};
use w11term::profiles::{BookmarkPeer, bookmark_directory};

#[derive(Clone)]
pub enum Action {
    Show,
    Back,
    Save(String),
    Open(String),
    Remove(String),
}

pub(in crate::app) struct List {
    pub(super) profile: String,
    paths: Vec<String>,
}

impl List {
    pub(in crate::app) fn search_rows(
        &self,
        origin: clipboard_paste::Origin,
        query: &str,
    ) -> Vec<Row> {
        let pattern = Query::names_and_details(query);
        let mut rows = self
            .paths
            .iter()
            .filter_map(|path| {
                let name = path.rsplit('/').next().unwrap_or(path);
                let rank = pattern.rank(name, &name.to_lowercase(), &path.to_lowercase())?;
                Some((rank, path))
            })
            .collect::<Vec<_>>();
        rows.sort_by_key(|(rank, _)| *rank);
        rows.into_iter()
            .map(|(_, path)| Row {
                id: CommandId::OpenSftpBookmark(origin, self.profile.clone(), path.clone()),
                label: path.clone(),
                chord: String::new(),
                enabled: true,
            })
            .collect()
    }

    pub(super) fn panel(
        &self,
        files: &FileDrawer,
        pane: u64,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let generation = files.generation;
        let button = |name: &str, action: Action| {
            Button::new()
                .automation_name(name)
                .on_click(ctx.callback(move |_| {
                    Message::Files(FileAction::Bookmarks(pane, generation, action.clone()))
                }))
        };
        let current = files.directory.as_deref().and_then(bookmark_directory);
        let mut header = vec![
            KeyedView::new(
                "heading",
                TextBlock::new()
                    .text(format!("Bookmarks · {}", self.profile))
                    .font_size(19.0),
            ),
            KeyedView::new(
                "back",
                button("Back to files", Action::Back).content("Back to files"),
            ),
        ];
        if let Some(path) = current {
            header.push(KeyedView::new(
                "path",
                TextBlock::new()
                    .text(path)
                    .text_wrapping(TextWrapping::Wrap),
            ));
            header.push(KeyedView::new(
                "save",
                button("Bookmark this folder", Action::Save(path.into()))
                    .is_enabled(!self.paths.iter().any(|saved| saved == path))
                    .content("Bookmark this folder"),
            ));
        }
        if !files.status.is_empty() {
            header.push(KeyedView::new(
                "status",
                TextBlock::new()
                    .text(&files.status)
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        if self.paths.is_empty() {
            header.push(KeyedView::new(
                "empty",
                TextBlock::new().text("No bookmarked folders"),
            ));
        }
        let rows = self.paths.iter().map(|path| {
            KeyedView::new(
                path.as_str(),
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .children((
                        button(&format!("Open bookmark {path}"), Action::Open(path.clone()))
                            .content(
                                TextBlock::new()
                                    .text(path)
                                    .text_wrapping(TextWrapping::Wrap),
                            ),
                        Border::new().grid_column(1).content(
                            button(
                                &format!("Remove bookmark {path}"),
                                Action::Remove(path.clone()),
                            )
                            .content("Remove"),
                        ),
                    )),
            )
        });
        Border::new()
            .padding(10.0)
            .background(Color::rgb(31, 32, 35))
            .content(
                Grid::new()
                    .rows([GridLength::Auto, GridLength::Star(1.0)])
                    .children((
                        StackPanel::new().spacing(6.0).keyed_children(header),
                        ScrollViewer::new()
                            .grid_row(1)
                            .content(StackPanel::new().spacing(4.0).keyed_children(rows)),
                    )),
            )
    }
}

impl FileDrawer {
    pub(super) fn check_bookmark(
        &mut self,
        store: &ProfileStore,
        profile: &str,
        peer: &BookmarkPeer,
        path: &str,
    ) -> Result<()> {
        let paths = store.list_bookmarks(profile, peer)?;
        let found = paths.iter().any(|saved| saved == path);
        if let Some(list) = self
            .bookmarks
            .as_mut()
            .filter(|list| list.profile == profile)
        {
            list.paths = paths;
        }
        ensure!(found, "This bookmark was removed");
        Ok(())
    }

    pub(super) fn bookmark_action(
        &mut self,
        pane: u64,
        action: Action,
        profile: Option<&str>,
        store: &ProfileStore,
        session: &Session,
        context: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        if matches!(action, Action::Back) {
            self.bookmarks = None;
            self.status.clear();
            return Ok(());
        }
        ensure!(
            !self.busy(),
            "Wait for the current file operation to finish"
        );
        let profile = profile.context("Bookmarks require a saved SSH profile")?;
        let connection = session
            .ssh_connection_at(self.generation)
            .context("The SSH connection has changed")?;
        let peer = BookmarkPeer::from_connection(&connection);
        if !matches!(action, Action::Show) {
            ensure!(
                self.bookmarks
                    .as_ref()
                    .is_some_and(|list| list.profile == profile),
                "Reopen bookmarks for the current profile"
            );
        }
        let paths = match action {
            Action::Show => store.list_bookmarks(profile, &peer)?,
            Action::Save(path) => {
                ensure!(
                    self.directory.as_deref().and_then(bookmark_directory) == Some(path.as_str()),
                    "The current folder has changed"
                );
                store.add_bookmark(profile, &peer, &path)?
            }
            Action::Remove(path) => store.remove_bookmark(profile, &peer, &path)?,
            Action::Open(path) => {
                self.check_bookmark(store, profile, &peer, &path)?;
                let description = format!("bookmark {path}");
                return self.browse_named(pane, session, path, description, None, context);
            }
            Action::Back => unreachable!(),
        };
        self.end_filter_edit();
        self.status.clear();
        self.bookmarks = Some(List {
            profile: profile.into(),
            paths,
        });
        Ok(())
    }
}

impl TerminalApp {
    pub(in crate::app) fn sftp_bookmark_origin(&self) -> Option<clipboard_paste::Origin> {
        let active = self.tabs.active_id()?;
        let Page::Terminal(tab) = &self.tabs.get(active)?.page else {
            return None;
        };
        let frame = tab.session.frames.load();
        if !tab.files.can_reveal_path()
            || tab.profile_name.is_none()
            || frame.prompt.is_some()
            || tab.session.prompts.current().is_some()
        {
            return None;
        }
        tab.session.ssh_connection_at(frame.connection_generation)?;
        Some(clipboard_paste::Origin {
            pane: tab.session.pane_id,
            group: self.tabs.group_id(active)?,
            connection: frame.connection_generation,
        })
    }

    pub(in crate::app) fn sftp_bookmark_list(
        &self,
        origin: clipboard_paste::Origin,
    ) -> Result<List> {
        ensure!(
            self.sftp_bookmark_origin() == Some(origin),
            "The SSH connection has changed"
        );
        let tab = self
            .tabs
            .active()
            .and_then(|active| match &active.page {
                Page::Terminal(tab) => Some(tab),
                _ => None,
            })
            .context("The SSH pane has closed")?;
        let profile = tab
            .profile_name
            .clone()
            .context("Bookmarks require a saved SSH profile")?;
        let connection = tab
            .session
            .ssh_connection_at(origin.connection)
            .context("The SSH connection has changed")?;
        let paths = self
            .store
            .list_bookmarks(&profile, &BookmarkPeer::from_connection(&connection))?;
        Ok(List { profile, paths })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_folder_names_and_literal_paths_without_changing_spelling() {
        let origin = clipboard_paste::Origin {
            pane: 7,
            group: 3,
            connection: 2,
        };
        let list = List {
            profile: "Fleet".into(),
            paths: [
                "/",
                "/build/Pilot's Work",
                "/build/archive/Pilot's Work",
                "/tmp/Pilot's Work",
                "/build/雪 logs",
            ]
            .map(str::to_owned)
            .to_vec(),
        };
        let rows = list.search_rows(origin, "^/build/ pltwrk !archive");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].id,
            CommandId::OpenSftpBookmark(origin, "Fleet".into(), "/build/Pilot's Work".into())
        );
        assert_eq!(
            list.search_rows(origin, r"^/build/雪\ logs$")[0].label,
            "/build/雪 logs"
        );
        assert_eq!(list.search_rows(origin, "^/$")[0].label, "/");
        assert!(list.search_rows(origin, "arcv pltwrk").is_empty());
    }
}
