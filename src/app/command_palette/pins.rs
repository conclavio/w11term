use super::*;
use w11term::palette_pins::{Entry, Kind, Store};

#[derive(Default)]
pub(in crate::app) struct PinnedActions {
    entries: Vec<Entry>,
    pub(in crate::app) error: Option<String>,
}

impl Row {
    fn pin_identity(&self) -> Option<(Kind, &str)> {
        let action = match &self.id {
            CommandId::Menu(label) => return Some((Kind::Menu, label)),
            CommandId::Profile(label) => return Some((Kind::Profile, label)),
            CommandId::UnavailablePin(entry) => return Some(entry.identity()),
            CommandId::Shortcut(shortcut)
            | CommandId::PaneFind(_, shortcut)
            | CommandId::TabAction(shortcut, _) => match shortcut {
                Shortcut::Fullscreen => "fullscreen",
                Shortcut::Zoom(1) => "increase_font_size",
                Shortcut::Zoom(-1) => "decrease_font_size",
                Shortcut::ResetZoom => "reset_font_size",
                _ => {
                    BINDINGS
                        .iter()
                        .find(|binding| Shortcut::from(binding.action) == *shortcut)?
                        .id
                }
            },
            CommandId::MovePaneToNewWindow(_) => "move_pane_to_new_window",
            CommandId::RenamePane(_) => "rename_pane",
            CommandId::SaveLiveProfile(_) => "save_ssh_profile",
            CommandId::QuickConnectSelection(_) => "quick_connect_selection",
            CommandId::FocusPreviousPane(_) => "focus_previous_pane",
            CommandId::SaveScrollback(_) => "save_scrollback",
            CommandId::CopyPaneText(_) => "copy_pane_text",
            CommandId::PaneImage(_, text_export::ImageDestination::Clipboard) => "copy_pane_image",
            CommandId::PaneImage(_, text_export::ImageDestination::File) => "save_pane_image",
            CommandId::ClearScrollback(_) => "clear_scrollback",
            CommandId::ScrollFailedCommand(_, true) => "previous_failed_command",
            CommandId::ScrollFailedCommand(_, false) => "next_failed_command",
            CommandId::ToggleScrollbackBookmark(_) => "toggle_scrollback_bookmark",
            CommandId::ScrollToBookmark(_, true) => "previous_bookmark",
            CommandId::ScrollToBookmark(_, false) => "next_bookmark",
            CommandId::FindScrollbackBookmark(..) => "find_scrollback_bookmark",
            CommandId::FindSftpFolder(scope, _) => match scope {
                SftpFolderScope::Bookmarks => "find_sftp_bookmark",
                SftpFolderScope::Visited => "find_visited_sftp_folder",
            },
            CommandId::FindSavedSftpCopies(_) => "find_saved_sftp_copies",
            CommandId::RecoverOfflineSftpCopies => "recover_offline_sftp_copies",
            CommandId::OpenSavedFileComparison => "open_saved_file_comparison",
            CommandId::OpenSavedFolderComparison => "open_saved_folder_comparison",
            CommandId::OpenDeploymentEvidence => "open_deployment_evidence",
            CommandId::CompareDeploymentEvidence => "compare_deployment_evidence",
            CommandId::OpenDeploymentComparisonBundle => "open_deployment_comparison_bundle",
            CommandId::FindSavedSftpSearch(_) => "find_saved_sftp_search",
            CommandId::FindSavedManuals => "find_saved_manuals",
            CommandId::FindSavedDiagnostics => "find_saved_diagnostics",
            CommandId::CompareDiagnosticHistory => "compare_diagnostic_history",
            CommandId::FindSavedCommands(_) => "find_saved_commands",
            CommandId::SelectAll(_) => "select_all",
            CommandId::CopySelection(_) => "copy_selection",
            CommandId::SharedFolders(_) => "shared_folders",
            CommandId::LocalForward(_) => "local_forward",
            CommandId::RestartExited(_) => "restart_exited_pane",
            CommandId::Clipboard(_, false) => "paste",
            CommandId::Clipboard(_, true) => "paste_raw",
            CommandId::ReopenClosedTab(_) => "reopen_closed_tab",
            CommandId::ReopenClosedPane(_) => "reopen_closed_pane",
            CommandId::RotateSplit(_) => "rotate_split",
            CommandId::BalancePanes(_) => "balance_panes",
            CommandId::OpenInDirectory(directory_split::Destination::Tab, _) => {
                "new_tab_in_current_directory"
            }
            CommandId::OpenInDirectory(directory_split::Destination::Split(Axis::Columns), _) => {
                "split_right_in_current_directory"
            }
            CommandId::OpenInDirectory(directory_split::Destination::Split(Axis::Rows), _) => {
                "split_below_in_current_directory"
            }
            CommandId::OpenExplorer(_) => "open_explorer",
            CommandId::CopyCurrentDirectory(_) => "copy_current_directory",
            CommandId::SplitOnSshConnection(Axis::Columns, _) => "split_right_on_ssh_connection",
            CommandId::SplitOnSshConnection(Axis::Rows, _) => "split_below_on_ssh_connection",
            _ => return None,
        };
        Some((Kind::Action, action))
    }
}

fn unique_match(rows: &[Row], entry: &Entry) -> Option<usize> {
    let mut choices = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.pin_identity() == Some(entry.identity()));
    let (first, row) = choices.next()?;
    if matches!(row.id, CommandId::UnavailablePin(_)) {
        return Some(first);
    }
    let second = choices.next();
    if second.is_none() {
        return Some(first);
    }
    second
        .into_iter()
        .chain(choices)
        .find_map(|(index, row)| matches!(row.id, CommandId::UnavailablePin(_)).then_some(index))
}

impl PinnedActions {
    pub(in crate::app) fn reload(&mut self) {
        self.apply(Store::user().and_then(|store| store.list()));
    }

    fn apply(&mut self, result: anyhow::Result<Vec<Entry>>) {
        match result {
            Ok(entries) => {
                self.entries = entries;
                self.error = None;
            }
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }

    pub(in crate::app) fn selected_state(&self, row: &Row) -> Option<bool> {
        let identity = row.pin_identity()?;
        let pinned = self
            .entries
            .iter()
            .any(|entry| entry.identity() == identity);
        (pinned || row.enabled).then_some(pinned)
    }

    pub(in crate::app) fn toggle(&mut self, row: &Row) {
        let Some(pinned) = self.selected_state(row) else {
            return;
        };
        let (kind, key) = row.pin_identity().expect("pinnable row has an identity");
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.identity() == (kind, key))
            .cloned()
            .unwrap_or_else(|| Entry {
                kind,
                key: key.into(),
                label: row.label.clone(),
            });
        self.apply(Store::user().and_then(|store| store.set(entry, !pinned)));
    }

    pub(super) fn add_unavailable(&self, rows: &mut Vec<Row>) {
        for entry in &self.entries {
            if unique_match(rows, entry).is_none() {
                rows.push(Row {
                    id: CommandId::UnavailablePin(entry.clone()),
                    label: format!("{} · Unavailable", diagnostics::safe_text(&entry.label)),
                    chord: String::new(),
                    enabled: false,
                });
            }
        }
    }

    pub(super) fn promote(&self, rows: &mut [Row]) -> usize {
        let mut count = 0;
        for entry in &self.entries {
            if let Some(index) = unique_match(&rows[count..], entry) {
                rows[count..=count + index].rotate_right(1);
                count += 1;
            }
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rename(pane: u64) -> Row {
        Row {
            id: CommandId::RenamePane(Some((pane, 1))),
            label: "Rename pane…".into(),
            chord: String::new(),
            enabled: true,
        }
    }

    fn settings() -> Row {
        Row {
            id: CommandId::Menu("Settings".into()),
            label: "Settings".into(),
            chord: String::new(),
            enabled: true,
        }
    }

    fn pins() -> PinnedActions {
        PinnedActions {
            entries: vec![Entry {
                kind: Kind::Action,
                key: "rename_pane".into(),
                label: "Rename pane…".into(),
            }],
            error: None,
        }
    }

    #[test]
    fn resolves_against_the_current_pane_and_keeps_unavailable_pins_removable() {
        let pins = pins();
        let mut rows = vec![settings(), rename(8)];
        pins.add_unavailable(&mut rows);
        assert_eq!(pins.promote(&mut rows), 1);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, rename(8).id);

        for mut rows in [vec![settings()], vec![settings(), rename(8), rename(9)]] {
            pins.add_unavailable(&mut rows);
            assert_eq!(pins.promote(&mut rows), 1);
            assert!(!rows[0].enabled);
            assert!(matches!(rows[0].id, CommandId::UnavailablePin(_)));
            assert_eq!(pins.selected_state(&rows[0]), Some(true));
        }
    }

    #[test]
    fn availability_keeps_the_original_pin_resolution_and_recent_sections() {
        let pins = pins();
        let mut recent = RecentActions::default();
        recent.record(&settings());
        let rows = || {
            let mut disabled = rename(9);
            disabled.enabled = false;
            vec![rename(8), disabled, settings()]
        };
        let all = CommandResults::window(rows(), "", false, &pins, &recent);
        assert_eq!((all.pinned_count, all.recent_count), (1, 1));
        assert!(matches!(all.rows[0].id, CommandId::UnavailablePin(_)));

        // Hiding the second candidate must not make the first an unambiguous pin.
        let available = CommandResults::window(rows(), "", true, &pins, &recent);
        assert_eq!((available.pinned_count, available.recent_count), (0, 1));
        assert_eq!(available.rows[0].label, "Settings");
        assert_eq!(available.rows[1].id, rename(8).id);
        assert_eq!(available.rows.len(), 2);

        let filtered =
            CommandResults::window(rows(), "^rename rnm !unavailable", true, &pins, &recent);
        assert_eq!((filtered.pinned_count, filtered.recent_count), (0, 0));
        assert_eq!(filtered.rows.len(), 1);
        assert_eq!(filtered.rows[0].id, rename(8).id);
    }
}
