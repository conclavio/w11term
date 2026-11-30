use super::*;
use command_palette::{CommandId, Row, query::Query};
use std::collections::BTreeMap;
use w11term::profiles::{BookmarkPeer, SavedSftpSearch};

#[derive(Clone)]
pub enum Action {
    Show,
    Close,
    Name(String),
    Select(String),
    Save,
    Run(String),
    Remove(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    profile: String,
    name: String,
    search: Arc<SavedSftpSearch>,
}

impl Choice {
    pub(in crate::app::file_drawer) fn verify(
        &self,
        store: &ProfileStore,
        profile: &str,
        peer: &BookmarkPeer,
    ) -> Result<&SavedSftpSearch> {
        ensure!(profile == self.profile, "The active SSH profile changed");
        check_unchanged(store, profile, peer, &self.name, &self.search)?;
        Ok(&self.search)
    }
}

pub(in crate::app) struct PickerEntries {
    profile: String,
    entries: BTreeMap<String, Arc<SavedSftpSearch>>,
}

impl PickerEntries {
    pub(in crate::app) fn search_rows(
        &self,
        origin: clipboard_paste::Origin,
        query: &str,
    ) -> Vec<Row> {
        let pattern = Query::names_and_details(query);
        let mut matches = self
            .entries
            .iter()
            .filter_map(|(name, search)| {
                let rank = pattern.rank(name, &name.to_lowercase(), &search.root.to_lowercase())?;
                Some((rank, name, search))
            })
            .collect::<Vec<_>>();
        matches.sort_by_key(|(rank, _, _)| *rank);
        matches
            .into_iter()
            .map(|(_, name, search)| Row {
                id: CommandId::RunSavedSftpSearch(
                    origin,
                    Choice {
                        profile: self.profile.clone(),
                        name: name.clone(),
                        search: search.clone(),
                    },
                ),
                label: name.clone(),
                chord: search.root.clone(),
                enabled: true,
            })
            .collect()
    }
}

fn check_unchanged(
    store: &ProfileStore,
    profile: &str,
    peer: &BookmarkPeer,
    name: &str,
    expected: &SavedSftpSearch,
) -> Result<()> {
    ensure!(
        store.list_sftp_searches(profile, peer)?.get(name) == Some(expected),
        "The saved search changed. Reopen saved searches."
    );
    Ok(())
}

impl TerminalApp {
    pub(in crate::app) fn sftp_saved_search_origin(&self) -> Option<clipboard_paste::Origin> {
        let (tab, origin) = self.sftp_folder_context()?;
        tab.profile_name.as_ref()?;
        Some(origin)
    }

    pub(in crate::app) fn sftp_saved_searches(
        &self,
        origin: clipboard_paste::Origin,
    ) -> Result<PickerEntries> {
        let (tab, _) = self
            .sftp_folder_context()
            .filter(|(_, current)| *current == origin)
            .context("The SSH connection has changed")?;
        let profile = tab
            .profile_name
            .clone()
            .context("Saved searches require a saved SSH profile")?;
        let connection = tab
            .session
            .ssh_connection_at(origin.connection)
            .context("The SSH connection has changed")?;
        let peer = BookmarkPeer::from_connection(&connection);
        let entries = self
            .store
            .list_sftp_searches(&profile, &peer)?
            .into_iter()
            .map(|(name, search)| (name, Arc::new(search)))
            .collect();
        Ok(PickerEntries { profile, entries })
    }
}

impl Panel {
    fn apply_preset(&mut self, search: &SavedSftpSearch) {
        self.root.clone_from(&search.root);
        self.query.clone_from(&search.query);
        self.filter.clone_from(&search.filter);
        self.size = search.filter.file_size.into();
        self.sort = search.sort;
        self.saved = None;
        self.clear_results();
    }
}

pub(super) struct List {
    pub(super) profile: String,
    entries: BTreeMap<String, SavedSftpSearch>,
    selection: Option<String>,
    name: String,
}

impl List {
    pub(super) fn view(
        &self,
        panel: &Panel,
        pane: u64,
        generation: u64,
        ready: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let serial = panel.serial;
        let dispatch = move |action| {
            Message::Files(FileAction::Search(
                pane,
                generation,
                super::Action::Saved(serial, action),
            ))
        };
        let button = |label: &str, action: Action, enabled| {
            Button::new()
                .automation_name(label)
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| dispatch(action.clone())))
                .content(label)
        };
        let name = TextBox::new()
            .grid_column(0)
            .min_width(0.0)
            .automation_name("Saved search name")
            .placeholder_text("Saved search name")
            .is_enabled(ready)
            .text(&self.name)
            .on_text_changed(ctx.callback(move |name| dispatch(Action::Name(name))));
        let save = Border::new().grid_column(1).content(button(
            "Save current search",
            Action::Save,
            ready && !self.name.trim().is_empty() && panel.can_search(),
        ));
        let mut rows = vec![
            KeyedView::new("hide", button("Hide saved searches", Action::Close, true)),
            KeyedView::new(
                "editor",
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(6.0)
                    .children((name, save)),
            ),
        ];
        let names: Vec<_> = self.entries.keys().cloned().collect();
        if names.is_empty() {
            rows.push(KeyedView::new(
                "empty",
                TextBlock::new().text("No saved searches"),
            ));
        } else {
            let selected_index = self
                .selection
                .as_ref()
                .and_then(|name| names.iter().position(|item| item == name));
            rows.push(KeyedView::new(
                "picker",
                ComboBox::new()
                    .automation_name("Saved SFTP searches")
                    .is_enabled(ready)
                    .items_source(names.clone())
                    .selected_index(selected_index)
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index
                            .and_then(|i| names.get(i))
                            .map_or(Message::ControlIdle, |name| {
                                dispatch(Action::Select(name.clone()))
                            })
                    })),
            ));
        }
        if let Some((name, search)) = self
            .selection
            .as_ref()
            .and_then(|name| self.entries.get_key_value(name))
        {
            let kind = RESULT_TYPES
                .iter()
                .find(|(kind, _)| *kind == search.filter.kind)
                .map_or("All types", |(_, label)| *label);
            let sort = RESULT_SORTS
                .iter()
                .find(|(sort, _)| *sort == search.sort)
                .map_or("Sort by folder", |(_, label)| *label);
            let query = if search.query.is_empty() {
                "Any name".into()
            } else {
                let mode = if search.filter.regex {
                    "Regex"
                } else {
                    "Contains"
                };
                let case = if search.filter.match_case {
                    "match case"
                } else {
                    "ignore case"
                };
                format!("{mode} “{}” · {case}", search.query)
            };
            let scope = if search.filter.match_path {
                " · Relative path"
            } else {
                ""
            };
            rows.push(KeyedView::new(
                "root",
                TextBlock::new()
                    .text(&search.root)
                    .text_wrapping(TextWrapping::Wrap),
            ));
            rows.push(KeyedView::new(
                "criteria",
                TextBlock::new()
                    .text(format!("{query}{scope} · {kind} · {sort}"))
                    .text_wrapping(TextWrapping::Wrap),
            ));
            if !search.filter.exclude_dir_regex.is_empty() {
                rows.push(KeyedView::new(
                    "exclusions",
                    TextBlock::new()
                        .text(format!(
                            "Exclude folders “{}”",
                            search.filter.exclude_dir_regex
                        ))
                        .text_wrapping(TextWrapping::Wrap),
                ));
            }
            let size = match (
                search.filter.file_size.minimum,
                search.filter.file_size.maximum,
            ) {
                (Some(min), Some(max)) => Some(format!("{min}–{max} bytes")),
                (Some(min), None) => Some(format!("At least {min} bytes")),
                (None, Some(max)) => Some(format!("At most {max} bytes")),
                (None, None) => None,
            };
            if let Some(size) = size {
                rows.push(KeyedView::new("size", TextBlock::new().text(size)));
            }
            let dates = &search.filter.modified_dates;
            let date_summary = match (dates.from.trim(), dates.through.trim()) {
                ("", "") => None,
                ("", through) => Some(format!("Modified through {through} local")),
                (from, "") => Some(format!("Modified from {from} local")),
                (from, through) => Some(format!("Modified {from} through {through} local")),
            };
            if let Some(summary) = date_summary {
                rows.push(KeyedView::new(
                    "dates",
                    TextBlock::new()
                        .text(summary)
                        .text_wrapping(TextWrapping::Wrap),
                ));
            }
            if !search.filter.content_query.is_empty() {
                rows.push(KeyedView::new(
                    "content",
                    TextBlock::new()
                        .text(format!("File text “{}”", search.filter.content_query))
                        .text_wrapping(TextWrapping::Wrap),
                ));
            }
            rows.push(KeyedView::new(
                "actions",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button("Run saved search", Action::Run(name.clone()), ready),
                        button("Remove saved search", Action::Remove(name.clone()), ready),
                    )),
            ));
        }
        StackPanel::new().spacing(6.0).keyed_children(rows)
    }
}

impl FileDrawer {
    pub(in crate::app::file_drawer) fn run_picker_search(
        &mut self,
        pane: u64,
        session: &Session,
        search: &SavedSftpSearch,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        self.cancel_preview();
        self.close_search();
        self.end_filter_edit();
        self.saved_search = None;
        self.bookmarks = None;
        let mut panel = Panel::new(self.dialog_serial, search.root.clone());
        panel.apply_preset(search);
        self.search = Some(panel);
        self.start_filename_search(pane, session, ctx, None);
        self.search_focus = self.search_serial();
    }

    pub(super) fn saved_search_action(
        &mut self,
        pane: u64,
        session: &Session,
        serial: u64,
        action: Action,
        profile: Option<(&str, &ProfileStore)>,
        ctx: &ComponentContext<TerminalApp>,
    ) -> Result<()> {
        let busy = self.busy();
        let Some(panel) = self.search.as_mut().filter(|panel| panel.serial == serial) else {
            return Ok(());
        };
        if matches!(action, Action::Close) {
            panel.saved = None;
            return Ok(());
        }
        if busy {
            return Ok(());
        }
        let (profile, store) = profile.context("Saved searches require a saved SSH profile")?;
        if matches!(action, Action::Show) {
            let connection = session
                .ssh_connection_at(self.generation)
                .context("The SSH connection has changed")?;
            let entries =
                store.list_sftp_searches(profile, &BookmarkPeer::from_connection(&connection))?;
            panel.saved = Some(List {
                profile: profile.into(),
                selection: entries.keys().next().cloned(),
                entries,
                name: String::new(),
            });
            return Ok(());
        }
        let Some(list) = panel.saved.as_mut().filter(|list| list.profile == profile) else {
            return Ok(());
        };
        let action = match action {
            Action::Name(name) => {
                list.name = name;
                return Ok(());
            }
            Action::Select(name) => {
                if list.entries.contains_key(&name) {
                    list.selection = Some(name);
                }
                return Ok(());
            }
            action => action,
        };
        let connection = session
            .ssh_connection_at(self.generation)
            .context("The SSH connection has changed")?;
        let peer = BookmarkPeer::from_connection(&connection);
        match action {
            Action::Save => {
                let name = list.name.trim().to_owned();
                let search = SavedSftpSearch {
                    root: panel.root.clone(),
                    query: panel.query.clone(),
                    filter: panel.size.apply(&panel.filter)?,
                    sort: panel.sort,
                };
                list.entries = store.save_sftp_search(profile, &peer, &name, search)?;
                list.selection = Some(name.clone());
                list.name.clear();
                self.status = format!("Saved search {name}");
            }
            Action::Remove(name) => {
                let expected = list
                    .entries
                    .get(&name)
                    .filter(|_| list.selection.as_ref() == Some(&name))
                    .context("Choose the saved search again")?;
                list.entries = store.remove_sftp_search(profile, &peer, &name, expected)?;
                list.selection = list.entries.keys().next().cloned();
                self.status = format!("Removed saved search {name}");
            }
            Action::Run(name) => {
                let expected = list
                    .entries
                    .get(&name)
                    .filter(|_| list.selection.as_ref() == Some(&name))
                    .context("Choose the saved search again")?;
                check_unchanged(store, profile, &peer, &name, expected)?;
                let search = expected.clone();
                panel.apply_preset(&search);
                self.start_filename_search(pane, session, ctx, None);
            }
            _ => unreachable!("handled when opening or editing saved searches"),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_uses_name_and_literal_root_and_keeps_the_exact_preset() {
        let saved = |root: &str| {
            Arc::new(SavedSftpSearch {
                root: root.into(),
                query: r"^build-[0-9]+\.log$".into(),
                filter: FilenameFilter {
                    regex: true,
                    match_path: true,
                    ..FilenameFilter::default()
                },
                sort: ResultSort::Largest,
            })
        };
        let deployment = saved("/srv/deploy logs");
        let picker = PickerEntries {
            profile: "Fleet".into(),
            entries: BTreeMap::from([
                ("Large build files".into(), deployment.clone()),
                ("Large build archive".into(), saved("/srv/archive")),
                ("Large build development".into(), saved("/tmp/deploy logs")),
            ]),
        };
        let origin = clipboard_paste::Origin {
            pane: 4,
            group: 2,
            connection: 1,
        };
        let rows = picker.search_rows(origin, "lrgbl ^/srv/ !archive");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].label.as_str(), rows[0].chord.as_str()),
            ("Large build files", "/srv/deploy logs")
        );
        assert_eq!(
            rows[0].id,
            CommandId::RunSavedSftpSearch(
                origin,
                Choice {
                    profile: "Fleet".into(),
                    name: "Large build files".into(),
                    search: deployment.clone(),
                },
            )
        );
        assert!(picker.search_rows(origin, "dplylgs").is_empty());
        let mut panel = Panel::new(3, "/other".into());
        panel.apply_preset(&deployment);
        assert_eq!(panel.root, deployment.root);
        assert_eq!(panel.query, deployment.query);
        assert_eq!(panel.filter, deployment.filter);
        assert_eq!(panel.sort, deployment.sort);
    }
}
