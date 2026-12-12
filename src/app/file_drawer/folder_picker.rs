use super::*;
use command_palette::{CommandId, Row, query::Query};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    Bookmarks,
    Visited,
    RecentFiles,
    RecentLogs,
}

impl Scope {
    pub(in crate::app) fn action_label(self) -> &'static str {
        match self {
            Self::Bookmarks => "Find SFTP bookmark…",
            Self::Visited => "Find visited SFTP folder…",
            Self::RecentFiles => "Find recent SFTP file…",
            Self::RecentLogs => "Find recent SFTP log…",
        }
    }

    fn available(self, tab: &LiveTab, generation: u64) -> bool {
        match self {
            Self::Bookmarks => tab.profile_name.is_some(),
            Self::RecentFiles => {
                tab.files.generation == generation
                    && tab.files.history.recent_files().next().is_some()
            }
            Self::RecentLogs => {
                tab.files.generation == generation
                    && tab.files.history.recent_logs().next().is_some()
            }
            Self::Visited => {
                tab.files.generation == generation && tab.files.history.visited().next().is_some()
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderSource {
    Bookmark(String),
    Visited,
    RecentFile,
    RecentLog,
}

impl FolderSource {
    pub(in crate::app) fn scope(&self) -> Scope {
        match self {
            Self::Bookmark(_) => Scope::Bookmarks,
            Self::Visited => Scope::Visited,
            Self::RecentFile => Scope::RecentFiles,
            Self::RecentLog => Scope::RecentLogs,
        }
    }
}

pub(in crate::app) struct Folders {
    source: FolderSource,
    paths: Vec<String>,
}

impl Folders {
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
                id: CommandId::OpenSftpFolder(origin, self.source.clone(), path.clone()),
                label: path.clone(),
                chord: String::new(),
                enabled: true,
            })
            .collect()
    }
}

impl TerminalApp {
    pub(super) fn sftp_folder_context(&self) -> Option<(&LiveTab, clipboard_paste::Origin)> {
        let active = self.tabs.active_id()?;
        let Page::Terminal(tab) = &self.tabs.get(active)?.page else {
            return None;
        };
        let frame = tab.session.frames.load();
        if !tab.files.can_reveal_path()
            || frame.prompt.is_some()
            || tab.session.prompts.current().is_some()
        {
            return None;
        }
        tab.session.ssh_connection_at(frame.connection_generation)?;
        let origin = clipboard_paste::Origin {
            pane: tab.session.pane_id,
            group: self.tabs.group_id(active)?,
            connection: frame.connection_generation,
        };
        Some((tab, origin))
    }

    pub(in crate::app) fn sftp_document_origin(&self) -> Option<clipboard_paste::Origin> {
        self.sftp_folder_context().map(|(_, origin)| origin)
    }

    pub(in crate::app) fn sftp_folder_origin(
        &self,
        scope: Scope,
    ) -> Option<clipboard_paste::Origin> {
        let (tab, origin) = self.sftp_folder_context()?;
        scope.available(tab, origin.connection).then_some(origin)
    }

    pub(in crate::app) fn sftp_picker_folders(
        &self,
        origin: clipboard_paste::Origin,
        scope: Scope,
    ) -> Result<Folders> {
        let (tab, _) = self
            .sftp_folder_context()
            .filter(|(tab, current)| *current == origin && scope.available(tab, origin.connection))
            .context("The SSH connection or SFTP path list has changed")?;
        let (source, paths) = match scope {
            Scope::RecentFiles => (
                FolderSource::RecentFile,
                tab.files
                    .history
                    .recent_files()
                    .map(str::to_owned)
                    .collect(),
            ),
            Scope::RecentLogs => (
                FolderSource::RecentLog,
                tab.files.history.recent_logs().map(str::to_owned).collect(),
            ),
            Scope::Visited => (
                FolderSource::Visited,
                tab.files.history.visited().map(str::to_owned).collect(),
            ),
            Scope::Bookmarks => {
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
                (FolderSource::Bookmark(profile), paths)
            }
        };
        Ok(Folders { source, paths })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_log_search_preserves_recency_and_disambiguates_duplicate_names_by_path() {
        let origin = clipboard_paste::Origin {
            pane: 3,
            group: 4,
            connection: 5,
        };
        let list = Folders {
            source: FolderSource::RecentLog,
            paths: [
                "/var/log/server.log",
                "/apps/staging/server.log",
                "/apps/live/server.log",
            ]
            .map(str::to_owned)
            .to_vec(),
        };
        assert_eq!(list.search_rows(origin, "")[0].label, "/var/log/server.log");
        let rows = list.search_rows(origin, "srvl ^/apps/ !staging");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].id,
            CommandId::OpenSftpFolder(
                origin,
                FolderSource::RecentLog,
                "/apps/live/server.log".into()
            )
        );
    }

    #[test]
    fn searches_folder_names_and_literal_paths_without_changing_spelling() {
        let origin = clipboard_paste::Origin {
            pane: 7,
            group: 3,
            connection: 2,
        };
        let list = Folders {
            source: FolderSource::Bookmark("Fleet".into()),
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
            CommandId::OpenSftpFolder(
                origin,
                FolderSource::Bookmark("Fleet".into()),
                "/build/Pilot's Work".into()
            )
        );
        assert_eq!(
            list.search_rows(origin, r"^/build/雪\ logs$")[0].label,
            "/build/雪 logs"
        );
        assert_eq!(list.search_rows(origin, "^/$")[0].label, "/");
        assert!(list.search_rows(origin, "arcv pltwrk").is_empty());
    }
}
