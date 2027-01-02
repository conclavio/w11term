use super::*;
use command_palette::{CommandId, Row, query::Query};
use w11term::profiles::{SftpFilePin, SftpPinList};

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
                tab.profile_name.is_some()
                    || (tab.files.generation == generation
                        && tab.files.history.recent_files().next().is_some())
            }
            Self::RecentLogs => {
                tab.profile_name.is_some()
                    || (tab.files.generation == generation
                        && tab.files.history.recent_logs().next().is_some())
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
    Visited {
        profile: Option<String>,
        bookmarked: bool,
    },
    RecentFile(Option<String>),
    PinnedFile(String, SftpFilePin),
    RecentLog(Option<String>),
}

impl FolderSource {
    fn resume_position(&self, recent: Option<PreviewKind>) -> Option<SourcePosition> {
        let Self::PinnedFile(_, SftpFilePin::Text { line, column }) = self else {
            return None;
        };
        let Some(PreviewKind::Text(Some(last))) = recent else {
            return None;
        };
        (Some(last.line) != *line || last.column != *column).then_some(last)
    }

    pub(in crate::app) fn scope(&self) -> Scope {
        match self {
            Self::Bookmark(_) => Scope::Bookmarks,
            Self::Visited { .. } => Scope::Visited,
            Self::RecentLog(_) | Self::PinnedFile(_, SftpFilePin::Log {}) => Scope::RecentLogs,
            Self::RecentFile(_) | Self::PinnedFile(..) => Scope::RecentFiles,
        }
    }

    pub(in crate::app) fn bookmark(&self) -> Option<(&str, bool)> {
        match self {
            Self::Bookmark(profile) => Some((profile, true)),
            Self::Visited {
                profile: Some(profile),
                bookmarked,
            } => Some((profile, *bookmarked)),
            _ => None,
        }
    }

    pub(in crate::app) fn pin_action(&self) -> Option<&'static str> {
        match self {
            Self::RecentFile(Some(_)) => Some("Pin file to profile"),
            Self::RecentLog(Some(_)) => Some("Pin log to profile"),
            Self::PinnedFile(_, SftpFilePin::Log {}) => Some("Unpin log"),
            Self::PinnedFile(..) => Some("Unpin file"),
            _ => self.bookmark().map(|(_, saved)| {
                if saved {
                    "Remove folder bookmark"
                } else {
                    "Bookmark folder"
                }
            }),
        }
    }

    fn detail(&self) -> String {
        match self {
            Self::Visited {
                bookmarked: true, ..
            } => "Bookmarked".into(),
            Self::PinnedFile(
                _,
                SftpFilePin::Text {
                    line: Some(line),
                    column,
                },
            ) => {
                let position = SourcePosition {
                    line: *line,
                    column: *column,
                };
                format!("Pinned · Line {position}")
            }
            Self::PinnedFile(..) => "Pinned".into(),
            _ => String::new(),
        }
    }
}

pub(in crate::app) struct Folders {
    paths: Vec<(String, FolderSource)>,
}

impl Folders {
    fn new(source: FolderSource, paths: Vec<String>) -> Self {
        Self {
            paths: paths
                .into_iter()
                .map(|path| (path, source.clone()))
                .collect(),
        }
    }

    fn visited(history: &FolderHistory, profile: Option<&str>, bookmarks: &[String]) -> Self {
        Self {
            paths: history
                .visited()
                .map(|path| {
                    let source = FolderSource::Visited {
                        profile: profile.map(str::to_owned),
                        bookmarked: bookmarks
                            .binary_search_by(|item| item.as_str().cmp(path))
                            .is_ok(),
                    };
                    (path.to_owned(), source)
                })
                .collect(),
        }
    }

    fn recent(
        list: SftpPinList,
        profile: Option<String>,
        pins: std::collections::BTreeMap<String, SftpFilePin>,
        history: Vec<&str>,
    ) -> Self {
        let mut paths = Vec::new();
        if let Some(name) = &profile {
            paths.extend(
                pins.iter().map(|(path, pin)| {
                    (path.clone(), FolderSource::PinnedFile(name.clone(), *pin))
                }),
            );
        }
        let source = match list {
            SftpPinList::Files => FolderSource::RecentFile(profile),
            SftpPinList::Logs => FolderSource::RecentLog(profile),
        };
        paths.extend(
            history
                .into_iter()
                .filter(|path| !pins.contains_key(*path))
                .map(|path| (path.to_owned(), source.clone())),
        );
        Self { paths }
    }

    pub(in crate::app) fn search_rows(
        &self,
        origin: clipboard_paste::Origin,
        query: &str,
    ) -> Vec<Row> {
        let pattern = Query::names_and_details(query);
        let mut rows = self
            .paths
            .iter()
            .filter_map(|(path, source)| {
                let name = path.rsplit('/').next().unwrap_or(path);
                let rank = pattern.rank(name, &name.to_lowercase(), &path.to_lowercase())?;
                Some((rank, (path, source)))
            })
            .collect::<Vec<_>>();
        rows.sort_by_key(|(rank, _)| *rank);
        rows.into_iter()
            .map(|(_, (path, source))| Row {
                id: CommandId::OpenSftpFolder(origin, source.clone(), path.clone()),
                label: path.clone(),
                chord: source.detail(),
                enabled: true,
            })
            .collect()
    }
}

impl TerminalApp {
    pub(in crate::app) fn sftp_resume_position(
        &self,
        origin: clipboard_paste::Origin,
        source: &FolderSource,
        path: &str,
    ) -> Option<SourcePosition> {
        let (tab, current) = self.sftp_folder_context()?;
        if current != origin || tab.files.generation != origin.connection {
            return None;
        }
        source.resume_position(tab.files.history.recent_preview(path))
    }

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

    pub(in crate::app) fn sftp_upload_origin(&self) -> Option<(clipboard_paste::Origin, String)> {
        let (tab, origin) = self.sftp_folder_context()?;
        let Source::Ssh(ssh) = &tab.source else {
            return None;
        };
        let path = uploads::reported_upload_directory(&tab.session, origin.connection, &ssh.host)?;
        Some((origin, path))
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
        match scope {
            Scope::RecentFiles | Scope::RecentLogs => {
                let history =
                    (tab.files.generation == origin.connection).then_some(&tab.files.history);
                let (list, recent): (_, Vec<_>) = if scope == Scope::RecentFiles {
                    (
                        SftpPinList::Files,
                        history
                            .into_iter()
                            .flat_map(FolderHistory::recent_files)
                            .collect(),
                    )
                } else {
                    (
                        SftpPinList::Logs,
                        history
                            .into_iter()
                            .flat_map(FolderHistory::recent_logs)
                            .collect(),
                    )
                };
                if let Some(profile) = &tab.profile_name {
                    let connection = tab
                        .session
                        .ssh_connection_at(origin.connection)
                        .context("The SSH connection has changed")?;
                    match self.store.sftp_pins(
                        profile,
                        &BookmarkPeer::from_connection(&connection),
                        list,
                    ) {
                        Ok(pins) => {
                            return Ok(Folders::recent(list, Some(profile.clone()), pins, recent));
                        }
                        Err(error) if recent.is_empty() => {
                            return Err(error);
                        }
                        // A missing or changed profile must not disable the in-memory history.
                        Err(_) => {}
                    }
                }
                Ok(Folders::recent(list, None, Default::default(), recent))
            }
            Scope::Bookmarks | Scope::Visited => {
                let saved = || -> Result<_> {
                    let profile = tab
                        .profile_name
                        .as_deref()
                        .context("Bookmarks require a saved SSH profile")?;
                    let connection = tab
                        .session
                        .ssh_connection_at(origin.connection)
                        .context("The SSH connection has changed")?;
                    let paths = self
                        .store
                        .list_bookmarks(profile, &BookmarkPeer::from_connection(&connection))?;
                    Ok((profile, paths))
                };
                if scope == Scope::Bookmarks {
                    let (profile, paths) = saved()?;
                    Ok(Folders::new(FolderSource::Bookmark(profile.into()), paths))
                } else {
                    // One-off and changed profiles can still browse their connection history.
                    Ok(match saved() {
                        Ok((profile, paths)) => {
                            Folders::visited(&tab.files.history, Some(profile), &paths)
                        }
                        Err(_) => Folders::visited(&tab.files.history, None, &[]),
                    })
                }
            }
        }
    }

    pub(in crate::app) fn check_sftp_picker_path(
        &self,
        origin: clipboard_paste::Origin,
        source: &FolderSource,
        path: &str,
    ) -> Result<()> {
        ensure!(
            w11term::profiles::bookmark_directory(path) == Some(path),
            "Choose an absolute SFTP path."
        );
        // The picker caches search rows. Recheck both the path and its
        // source, including the authenticated peer for saved bookmarks and pins.
        let present = if matches!(source, FolderSource::Visited { .. }) {
            // Toggling a bookmark elsewhere does not invalidate a visit.
            self.sftp_folder_context().is_some_and(|(tab, current)| {
                current == origin
                    && tab.files.generation == origin.connection
                    && tab.files.history.visited().any(|p| p == path)
            })
        } else {
            self.sftp_picker_folders(origin, source.scope())?
                .paths
                .iter()
                .any(|(folder, kind)| folder == path && kind == source)
        };
        ensure!(
            present,
            "This path is no longer in the list. Reopen the search."
        );
        Ok(())
    }

    pub(in crate::app) fn toggle_sftp_pin(
        &mut self,
        origin: clipboard_paste::Origin,
        source: &FolderSource,
        path: &str,
    ) -> Result<Folders> {
        let (tab, _) = self
            .sftp_folder_context()
            .filter(|(_, current)| *current == origin)
            .context("The SSH connection has changed")?;
        if let Some((profile, bookmarked)) = source.bookmark() {
            ensure!(
                tab.profile_name.as_deref() == Some(profile),
                "The active SSH profile changed"
            );
            let connection = tab
                .session
                .ssh_connection_at(origin.connection)
                .context("The SSH connection has changed")?;
            let peer = BookmarkPeer::from_connection(&connection);
            if matches!(source, FolderSource::Visited { .. }) {
                ensure!(
                    tab.files.generation == origin.connection
                        && tab.files.history.visited().any(|p| p == path),
                    "The folder is no longer in this connection's history"
                );
            }
            let paths = if bookmarked {
                self.store.remove_bookmark(profile, &peer, path)?
            } else {
                self.store.add_bookmark(profile, &peer, path)?
            };
            let folders = match source {
                FolderSource::Visited { .. } => {
                    Folders::visited(&tab.files.history, Some(profile), &paths)
                }
                _ => Folders::new(source.clone(), paths.clone()),
            };
            if let Some(id) = self.tabs.active_id()
                && let Some(AppTab {
                    page: Page::Terminal(tab),
                    ..
                }) = self.tabs.get_mut(id)
            {
                tab.files.refresh_bookmarks(profile, paths);
            }
            return Ok(folders);
        }
        let (profile, pin, save) = match source {
            FolderSource::RecentFile(Some(profile))
                if tab.files.generation == origin.connection =>
            {
                let pin = match tab.files.history.recent_preview(path) {
                    Some(PreviewKind::Image) => SftpFilePin::Image {},
                    Some(PreviewKind::Text(position)) => SftpFilePin::Text {
                        line: position.map(|p| p.line),
                        column: position.and_then(|p| p.column),
                    },
                    _ => bail!("The file is no longer in this connection's history"),
                };
                (profile, pin, true)
            }
            FolderSource::RecentLog(Some(profile)) if tab.files.generation == origin.connection => {
                ensure!(
                    tab.files.history.recent_logs().any(|recent| recent == path),
                    "The log is no longer in this connection's history"
                );
                (profile, SftpFilePin::Log {}, true)
            }
            FolderSource::PinnedFile(profile, pin) => (profile, *pin, false),
            _ => bail!("Choose a file from a saved SSH profile"),
        };
        ensure!(
            tab.profile_name.as_ref() == Some(profile),
            "The active SSH profile changed"
        );
        let connection = tab
            .session
            .ssh_connection_at(origin.connection)
            .context("The SSH connection has changed")?;
        self.store.set_sftp_file_pin(
            profile,
            &BookmarkPeer::from_connection(&connection),
            path,
            pin,
            save,
        )?;
        self.sftp_picker_folders(origin, source.scope())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visited_folders_keep_recency_and_exact_case_when_showing_bookmarks() {
        let mut history = FolderHistory::default();
        history.listed("/Work", None);
        history.listed("/work", None);
        let origin = clipboard_paste::Origin {
            pane: 3,
            group: 1,
            connection: 2,
        };
        let list = Folders::visited(&history, Some("Ops"), &["/".into(), "/Work".into()]);
        let rows = list.search_rows(origin, "");
        assert_eq!(rows[0].label, "/work");
        assert_eq!(rows[0].chord, "");
        assert_eq!(rows[1].chord, "Bookmarked");
        assert_eq!(list.paths[0].1.pin_action(), Some("Bookmark folder"));
        assert_eq!(list.paths[1].1.pin_action(), Some("Remove folder bookmark"));
        let no_profile = Folders::visited(&history, None, &[]);
        assert_eq!(no_profile.paths[0].1.pin_action(), None);
        assert_eq!(no_profile.search_rows(origin, "wrk").len(), 2);
    }

    #[test]
    fn pinned_locations_precede_recent_files_without_duplicates_or_changing_history() {
        let origin = clipboard_paste::Origin {
            pane: 3,
            group: 4,
            connection: 5,
        };
        let mut history = FolderHistory::default();
        history.viewed_file("/app/log", PreviewKind::Text(None));
        history.viewed_file("/app/image.png", PreviewKind::Image);
        let pin = SftpFilePin::Text {
            line: NonZeroUsize::new(12),
            column: NonZeroUsize::new(5),
        };
        let pins = [("/app/log".into(), pin)].into();
        let list = Folders::recent(
            SftpPinList::Files,
            Some("test".into()),
            pins,
            history.recent_files().collect(),
        );
        let rows = list.search_rows(origin, "");
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0].id,
            CommandId::OpenSftpFolder(
                origin,
                FolderSource::PinnedFile("test".into(), pin),
                "/app/log".into()
            )
        );
        assert_eq!(rows[0].chord, "Pinned · Line 12:5");
        assert_eq!(rows[1].label, "/app/image.png");
        assert_eq!(
            history.recent_preview("/app/log"),
            Some(PreviewKind::Text(None))
        );
        assert_eq!(list.search_rows(origin, "img").len(), 1);
        assert_eq!(FolderSource::RecentFile(None).pin_action(), None);
    }

    #[test]
    fn only_a_distinct_text_position_can_resume_beside_a_pin() {
        let pin = FolderSource::PinnedFile(
            "test".into(),
            SftpFilePin::Text {
                line: NonZeroUsize::new(8),
                column: NonZeroUsize::new(2),
            },
        );
        let same = document_position("8:2").unwrap();
        assert_eq!(pin.resume_position(Some(PreviewKind::Text(same))), None);
        for last in [
            None,
            Some(PreviewKind::Image),
            Some(PreviewKind::Text(None)),
        ] {
            assert_eq!(pin.resume_position(last), None);
        }
        for location in ["8:4", "9", "8"] {
            let last = document_position(location).unwrap();
            assert_eq!(pin.resume_position(Some(PreviewKind::Text(last))), last);
        }
        for source in [
            FolderSource::RecentFile(Some("test".into())),
            FolderSource::PinnedFile("test".into(), SftpFilePin::Image {}),
            FolderSource::PinnedFile("test".into(), SftpFilePin::Log {}),
        ] {
            assert_eq!(source.resume_position(Some(PreviewKind::Text(same))), None);
        }
    }

    #[test]
    fn recent_log_search_preserves_recency_and_disambiguates_duplicate_names_by_path() {
        let origin = clipboard_paste::Origin {
            pane: 3,
            group: 4,
            connection: 5,
        };
        let list = Folders::recent(
            SftpPinList::Logs,
            None,
            Default::default(),
            [
                "/var/log/server.log",
                "/apps/staging/server.log",
                "/apps/live/server.log",
            ]
            .to_vec(),
        );
        assert_eq!(list.search_rows(origin, "")[0].label, "/var/log/server.log");
        let rows = list.search_rows(origin, "srvl ^/apps/ !staging");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].id,
            CommandId::OpenSftpFolder(
                origin,
                FolderSource::RecentLog(None),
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
        let list = Folders::new(
            FolderSource::Bookmark("Fleet".into()),
            [
                "/",
                "/build/Pilot's Work",
                "/build/archive/Pilot's Work",
                "/tmp/Pilot's Work",
                "/build/雪 logs",
            ]
            .map(str::to_owned)
            .to_vec(),
        );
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
