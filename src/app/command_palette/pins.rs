use super::*;
use w11term::palette_pins::{Entry, Kind, Store, menu_toggle_identity};

#[derive(Default)]
pub(in crate::app) struct PinnedActions {
    entries: Vec<Entry>,
    pub(in crate::app) error: Option<String>,
}

impl Row {
    pub(super) fn toggle_identity(&self) -> Option<(Kind, &'static str)> {
        match &self.id {
            CommandId::Menu(label) => menu_toggle_identity(label),
            CommandId::CommandNotification(_, rule, _) => {
                Some((Kind::Menu, attention::command_rule_label(*rule)))
            }
            CommandId::SshDisconnects(..) => Some((Kind::Menu, attention::SSH_DISCONNECTS)),
            CommandId::Shortcut(Shortcut::Fullscreen) => Some((Kind::Action, "fullscreen")),
            CommandId::Shortcut(Shortcut::FocusMode) => Some((Kind::Action, "focus_mode")),
            CommandId::Shortcut(Shortcut::DropDown) => Some((Kind::Action, "drop_down")),
            CommandId::Shortcut(Shortcut::DropDownAutoHide) => {
                Some((Kind::Action, "drop_down_auto_hide"))
            }
            CommandId::Shortcut(Shortcut::ToggleTabSidebar) => {
                Some((Kind::Action, KeyAction::ToggleTabSidebar.binding().id))
            }
            CommandId::Shortcut(Shortcut::AlwaysOnTop) => Some((Kind::Action, "always_on_top")),
            _ => None,
        }
    }

    fn pin_identity(&self) -> Option<(Kind, &str)> {
        if let Some(identity) = self.toggle_identity() {
            return Some(identity);
        }
        let action = match &self.id {
            CommandId::Menu(label) => return Some((Kind::Menu, label)),
            CommandId::Shortcut(Shortcut::SshHealth) => return Some((Kind::Menu, health::LABEL)),
            CommandId::Shortcut(Shortcut::SftpFiles) => return Some((Kind::Menu, "SFTP files")),
            CommandId::WatchOutput(_, choice) => return Some((Kind::Menu, choice.label)),
            // Preserve pins and history saved before rename actions had bindings.
            CommandId::TabAction(Shortcut::RenameTab, _)
            | CommandId::Shortcut(Shortcut::RenameTab) => {
                return Some((Kind::Menu, tab_title::RENAME_TAB));
            }
            CommandId::Shortcut(Shortcut::RenameWindow) => {
                return Some((Kind::Menu, tab_title::RENAME_WINDOW));
            }
            CommandId::Profile(label) => return Some((Kind::Profile, label)),
            // Keep pins saved before the profile actions became remappable.
            CommandId::Shortcut(Shortcut::QuickConnect) => {
                return Some((Kind::Profile, quick_connect::LABEL));
            }
            CommandId::Shortcut(Shortcut::NewProfile) => {
                return Some((Kind::Profile, NEW_PROFILE));
            }
            CommandId::Shortcut(Shortcut::FindProfile) => {
                return Some((Kind::Profile, FIND_PROFILE_LABEL));
            }
            CommandId::Shortcut(Shortcut::OpenProfileInNewWindow) => {
                return Some((Kind::Profile, WINDOW_PROFILE_LABEL));
            }
            CommandId::Shortcut(Shortcut::FindProfileSplit(Axis::Columns)) => {
                return Some((Kind::Menu, SPLIT_RIGHT_PROFILE_LABEL));
            }
            CommandId::Shortcut(Shortcut::FindProfileSplit(Axis::Rows)) => {
                return Some((Kind::Menu, SPLIT_BELOW_PROFILE_LABEL));
            }
            CommandId::UnavailablePin(entry) => return Some(entry.identity()),
            CommandId::Shortcut(shortcut)
            | CommandId::PaneFind(_, shortcut)
            | CommandId::TabAction(shortcut, _) => match shortcut {
                Shortcut::Fullscreen => "fullscreen",
                Shortcut::Zoom(1) => "increase_font_size",
                Shortcut::Zoom(-1) => "decrease_font_size",
                Shortcut::ResetZoom => "reset_font_size",
                Shortcut::TestConnection(_) => KeyAction::TestConnection.binding().id,
                _ => {
                    BINDINGS
                        .iter()
                        .find(|binding| Shortcut::from(binding.action) == *shortcut)?
                        .id
                }
            },
            CommandId::MovePaneToNewWindow(_) => "move_pane_to_new_window",
            CommandId::RenamePane(_) => "rename_pane",
            CommandId::SaveLiveProfile(live_profile::Kind::Ssh, _) => "save_ssh_profile",
            CommandId::SaveLiveProfile(live_profile::Kind::Local, _) => "save_local_profile",
            CommandId::CopySshAddress(_) => "copy_ssh_address",
            CommandId::CopySshRoute(_) => "copy_verified_ssh_route",
            CommandId::SshSetupStatus(_) => "ssh_setup_status",
            CommandId::SetupSshProfile(_, _, profile_dotfiles::account::Section::Tools) => {
                "setup_ssh_tools"
            }
            CommandId::SetupSshProfile(_, _, profile_dotfiles::account::Section::Dotfiles) => {
                "setup_ssh_dotfiles"
            }
            CommandId::QuickConnectSelection(_) => "quick_connect_selection",
            CommandId::FindSelectedInHealth(_, item) => item.pin_key(),
            CommandId::FocusPreviousPane(_) => "focus_previous_pane",
            CommandId::FocusLastUsedSplit(_) => "focus_last_used_split",
            CommandId::PaneHistory(false, _) => "pane_history_back",
            CommandId::PaneHistory(true, _) => "pane_history_forward",
            CommandId::FocusUnread(false, _) => "focus_next_unread",
            CommandId::FocusUnread(true, _) => "focus_previous_unread",
            CommandId::FocusWaiting(false, _) => "focus_next_waiting",
            CommandId::FocusWaiting(true, _) => "focus_previous_waiting",
            CommandId::MarkSourceRead(_) => "mark_source_read",
            CommandId::ShowPaneAlerts(_) => KeyAction::ShowPaneAlerts.binding().id,
            CommandId::SaveScrollback(_) => "save_scrollback",
            CommandId::CopyPaneText(_, PaneTextFormat::Plain) => {
                KeyAction::CopyPaneText.binding().id
            }
            CommandId::CopyPaneText(_, PaneTextFormat::Markdown) => {
                KeyAction::CopyPaneTextMarkdown.binding().id
            }
            CommandId::PaneText(request) => request.identity(),
            CommandId::PaneImage(_, text_export::ImageDestination::Clipboard) => "copy_pane_image",
            CommandId::PaneImage(_, text_export::ImageDestination::File) => "save_pane_image",
            CommandId::ClearScrollback(_) => "clear_scrollback",
            CommandId::CommandInView(operation, _) => operation.action().binding().id,
            CommandId::CommandReferenceInView(action) => action.identity(),
            CommandId::CompareRunInView(target) => target.identity(),
            CommandId::ScrollVisiblePage(_, true) => KeyAction::ScrollVisiblePanesUp.binding().id,
            CommandId::ScrollVisiblePage(_, false) => {
                KeyAction::ScrollVisiblePanesDown.binding().id
            }
            CommandId::ScrollMark(_, MarkAction::Line(true)) => {
                KeyAction::ScrollUpLine.binding().id
            }
            CommandId::ScrollMark(_, MarkAction::Line(false)) => {
                KeyAction::ScrollDownLine.binding().id
            }
            CommandId::ScrollMark(_, MarkAction::Toggle) => KeyAction::ToggleBookmark.binding().id,
            CommandId::ScrollMark(_, MarkAction::History { forward: false }) => {
                KeyAction::ScrollbackBack.binding().id
            }
            CommandId::ScrollMark(_, MarkAction::History { forward: true }) => {
                KeyAction::ScrollbackForward.binding().id
            }
            CommandId::ScrollMark(_, MarkAction::Bookmark(true)) => {
                KeyAction::PreviousBookmark.binding().id
            }
            CommandId::ScrollMark(_, MarkAction::Bookmark(false)) => {
                KeyAction::NextBookmark.binding().id
            }
            CommandId::ScrollMark(_, MarkAction::CommandOutput(true)) => {
                KeyAction::PreviousCommandOutput.binding().id
            }
            CommandId::ScrollMark(_, MarkAction::CommandOutput(false)) => {
                KeyAction::NextCommandOutput.binding().id
            }
            CommandId::ScrollMark(_, MarkAction::Failed(true)) => {
                KeyAction::PreviousFailedCommand.binding().id
            }
            CommandId::ScrollMark(_, MarkAction::Failed(false)) => {
                KeyAction::NextFailedCommand.binding().id
            }
            CommandId::FindScrollbackBookmark(BookmarkScope::Window) => "find_window_bookmarks",
            CommandId::FindScrollbackBookmark(BookmarkScope::Pane(..)) => {
                "find_scrollback_bookmark"
            }
            CommandId::FindSftpFolder(scope, _) => match scope {
                SftpFolderScope::Bookmarks => "find_sftp_bookmark",
                SftpFolderScope::Visited => "find_visited_sftp_folder",
                SftpFolderScope::RecentFiles => "find_recent_sftp_file",
                SftpFolderScope::RecentLogs => "find_recent_sftp_log",
            },
            CommandId::FindSavedSftpCopies(_) => "find_saved_sftp_copies",
            CommandId::OpenSftpDocument(DocumentView::Log, _) => "open_sftp_log",
            CommandId::OpenSftpDocument(DocumentView::File, _) => "preview_sftp_file",
            CommandId::OpenSftpDocument(DocumentView::Compare(_), _) => "compare_sftp_file",
            CommandId::CompareSftpFolder(..) => "compare_sftp_folder",
            CommandId::UploadCopiedHere(_) => "upload_copied_here",
            CommandId::RecoverOfflineSftpCopies => "recover_offline_sftp_copies",
            CommandId::OpenSavedFileComparison => "open_saved_file_comparison",
            CommandId::OpenSavedFolderComparison => "open_saved_folder_comparison",
            CommandId::OpenDeploymentEvidence => "open_deployment_evidence",
            CommandId::CompareDeploymentEvidence => "compare_deployment_evidence",
            CommandId::OpenDeploymentComparisonBundle => "open_deployment_comparison_bundle",
            CommandId::FindSavedSftpSearch(_) => "find_saved_sftp_search",
            CommandId::FindSavedManuals => "find_saved_manuals",
            CommandId::FindMatchingProfiles(_) => "find_matching_ssh_profiles",
            CommandId::FindProfileForShortcut => "save_profile_shortcut",
            CommandId::ChoosePowerShellFolder => "choose_powershell_folder",
            CommandId::ChooseDropDownHeight => "choose_drop_down_height",
            CommandId::ChooseScrollbackPosition(_) => "choose_scrollback_position",
            CommandId::ChooseTitleBar => "choose_title_bar",
            CommandId::FindSavedDiagnostics => "find_saved_diagnostics",
            CommandId::CompareDiagnosticHistory => "compare_diagnostic_history",
            CommandId::FindSavedCommands(_) => "find_saved_commands",
            CommandId::SelectAll(_) => "select_all",
            CommandId::CopySelection(_, keyboard_copy::Format::Original) => "copy_selection",
            CommandId::CopySelection(_, keyboard_copy::Format::OneLine) => {
                "copy_selection_one_line"
            }
            CommandId::CopySelection(_, keyboard_copy::Format::Markdown) => {
                KeyAction::CopySelectionMarkdown.binding().id
            }
            CommandId::SharedFolders(_) => "shared_folders",
            CommandId::LocalForward(_) => "local_forward",
            CommandId::RestartExited(_) => "restart_exited_pane",
            CommandId::Clipboard(_, clipboard_paste::Mode::Normal) => "paste",
            CommandId::Clipboard(_, clipboard_paste::Mode::Raw) => "paste_raw",
            CommandId::Clipboard(_, clipboard_paste::Mode::OneLine) => "paste_one_line",
            CommandId::ReopenClosedTab(_) => "reopen_closed_tab",
            CommandId::ReopenClosedPane(_) => "reopen_closed_pane",
            CommandId::RotateSplit(_) => "rotate_split",
            CommandId::BalancePanes(_) => "balance_panes",
            CommandId::ArrangePanes(Arrangement::Grid, _) => "arrange_panes_grid",
            CommandId::ArrangePanes(Arrangement::Columns, _) => "arrange_panes_columns",
            CommandId::ArrangePanes(Arrangement::Rows, _) => "arrange_panes_rows",
            CommandId::ApplyWorkspaceLayout(_) => KeyAction::ApplyWorkspaceLayout.binding().id,
            CommandId::RestorePaneLayout(target) => match target.direction() {
                LayoutDirection::Undo => KeyAction::UndoPaneLayout.binding().id,
                LayoutDirection::Redo => KeyAction::RedoPaneLayout.binding().id,
            },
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
            CommandId::SaveFolderShortcut(_) => "save_folder_shortcut",
            CommandId::DuplicateProfileInFolder(_) => "duplicate_profile_in_folder",
            CommandId::CopyCurrentDirectory(_) => "copy_current_directory",
            CommandId::OpenOnSshConnection(directory_split::Destination::Tab, _) => {
                "new_tab_on_ssh_connection"
            }
            CommandId::OpenOnSshConnection(
                directory_split::Destination::Split(Axis::Columns),
                _,
            ) => "split_right_on_ssh_connection",
            CommandId::OpenOnSshConnection(directory_split::Destination::Split(Axis::Rows), _) => {
                "split_below_on_ssh_connection"
            }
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

    pub(in crate::app) fn move_pair(
        &self,
        results: &CommandResults,
        selected: usize,
        up: bool,
    ) -> Option<[Entry; 2]> {
        // Use the promoted section, not search ranks or the full on-disk list.
        let pins = results.rows.get(..results.pinned_count)?;
        let neighbor = selected.checked_add_signed(if up { -1 } else { 1 })?;
        let resolve = |index: usize| {
            let id = pins.get(index)?.pin_identity()?;
            self.entries
                .iter()
                .find(|entry| entry.identity() == id)
                .cloned()
        };
        Some([resolve(selected)?, resolve(neighbor)?])
    }

    pub(in crate::app) fn swap(&mut self, pair: &[Entry; 2]) {
        let result = Store::user().and_then(|store| store.swap(&self.entries, pair));
        if result.is_err() {
            self.reload();
        }
        self.apply(result);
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

    pub(super) fn resolved(&self, rows: &[Row]) -> Vec<CommandId> {
        self.entries
            .iter()
            .filter_map(|entry| unique_match(rows, entry))
            .map(|index| rows[index].id.clone())
            .collect()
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
    fn only_the_visible_pinned_section_has_reorder_neighbors() {
        let mut pins = pins();
        let first = pins.entries[0].clone();
        let hidden = Entry {
            kind: Kind::Profile,
            key: "Offline".into(),
            label: "Offline".into(),
        };
        let last = Entry {
            kind: Kind::Menu,
            key: "Settings".into(),
            label: "Settings".into(),
        };
        pins.entries.extend([hidden.clone(), last.clone()]);
        let list = |query, available| {
            CommandResults::window(
                vec![settings(), rename(8)],
                vec![],
                query,
                available,
                &pins,
                &RecentActions::default(),
                None,
            )
        };
        let all = list("", false);
        assert_eq!(pins.move_pair(&all, 1, true), Some([hidden, first.clone()]));
        let visible = list("", true);
        assert_eq!(pins.move_pair(&visible, 0, true), None);
        assert_eq!(pins.move_pair(&visible, 1, false), None);
        assert_eq!(pins.move_pair(&visible, 0, false), Some([first, last]));
        assert_eq!(pins.move_pair(&list("is:pinned", false), 0, false), None);
    }

    #[test]
    fn saved_layout_picker_pin_stays_bound_to_the_action_across_tabs() {
        let mut tabs = Tabs::default();
        let mut row = Row {
            id: CommandId::Shortcut(Shortcut::ApplyWorkspaceLayout),
            label: KeyAction::ApplyWorkspaceLayout.binding().label.into(),
            chord: String::new(),
            enabled: false,
        };
        let pin = Some((Kind::Action, "apply_workspace_layout"));
        assert_eq!(row.pin_identity(), pin);
        for axis in [Axis::Columns, Axis::Rows] {
            let left = tabs.insert(());
            tabs.split(left, (), axis).unwrap();
            row.id = CommandId::ApplyWorkspaceLayout(tabs.pane_balance().unwrap());
            row.enabled = true;
            assert_eq!(row.pin_identity(), pin);
        }
    }

    #[test]
    fn pane_layout_pins_keep_their_direction_with_or_without_an_available_edit() {
        let mut tabs = Tabs::default();
        let left = tabs.insert(());
        tabs.split(left, (), Axis::Columns).unwrap();
        assert!(tabs.set_ratio(&[], 0.3));
        let undo = tabs.pane_restore(LayoutDirection::Undo).unwrap();
        assert!(tabs.balance_panes(undo.measure(6.0, |_, _| Some((160.0, 16.0))).unwrap()));
        let redo = tabs.pane_restore(LayoutDirection::Redo).unwrap();
        for (action, target, key) in [
            (KeyAction::UndoPaneLayout, undo, "undo_pane_layout"),
            (KeyAction::RedoPaneLayout, redo, "redo_pane_layout"),
        ] {
            let mut row = Row {
                id: CommandId::Shortcut(Shortcut::from(action)),
                label: action.binding().label.into(),
                chord: String::new(),
                enabled: false,
            };
            assert_eq!(row.pin_identity(), Some((Kind::Action, key)));
            row.id = CommandId::RestorePaneLayout(target);
            row.enabled = true;
            assert_eq!(row.pin_identity(), Some((Kind::Action, key)));
        }
    }

    #[test]
    fn remappable_actions_still_match_their_original_pins() {
        for (id, key) in [
            (CommandId::Shortcut(Shortcut::SshHealth), "SSH Health"),
            (CommandId::Shortcut(Shortcut::SftpFiles), "SFTP files"),
            (
                CommandId::TabAction(Shortcut::RenameTab, Some(8)),
                "Rename tab…",
            ),
            (
                CommandId::Shortcut(Shortcut::RenameWindow),
                "Rename window…",
            ),
        ] {
            let row = Row {
                id,
                chord: "F13".into(),
                ..settings()
            };
            assert_eq!(row.pin_identity(), Some((Kind::Menu, key)));
        }
        assert_eq!(
            rename(5).pin_identity(),
            Some((Kind::Action, "rename_pane"))
        );
    }

    #[test]
    fn matching_profile_pins_follow_the_active_address_without_persisting_it() {
        for address in ["a@server:22", "b@other:2222"] {
            let row = Row {
                id: CommandId::FindMatchingProfiles(address.into()),
                label: KeyAction::FindMatchingProfiles.binding().label.into(),
                ..settings()
            };
            assert_eq!(
                row.pin_identity(),
                Some((Kind::Action, "find_matching_ssh_profiles"))
            );
        }
    }

    #[test]
    fn recent_ssh_search_pins_only_the_finder() {
        let finder = Row {
            id: CommandId::Shortcut(Shortcut::FindRecentAddress),
            label: KeyAction::FindRecentAddress.binding().label.into(),
            chord: "F13".into(),
            ..settings()
        };
        assert_eq!(
            finder.pin_identity(),
            Some((Kind::Action, "find_recent_ssh_address"))
        );
        let address = Row {
            id: CommandId::ReviewRecentAddress("user@host".into(), Some("user@host:22".into())),
            ..settings()
        };
        assert_eq!(address.pin_identity(), None);
    }

    #[test]
    fn draft_finder_keeps_its_original_action_key_after_remapping() {
        let entry = Entry {
            kind: Kind::Action,
            key: "find_unsaved_drafts".into(),
            label: "Find unsaved drafts…".into(),
        };
        let finder = Row {
            id: CommandId::Shortcut(Shortcut::FindUnsavedDrafts),
            label: entry.label.clone(),
            chord: "F13".into(),
            enabled: true,
        };
        assert_eq!(unique_match(&[finder], &entry), Some(0));
    }

    #[test]
    fn saved_profile_finder_pins_resolve_after_remapping() {
        for (shortcut, kind, label) in [
            (Shortcut::FindProfile, Kind::Profile, FIND_PROFILE_LABEL),
            (Shortcut::QuickConnect, Kind::Profile, quick_connect::LABEL),
            (Shortcut::NewProfile, Kind::Profile, NEW_PROFILE),
            (
                Shortcut::OpenProfileInNewWindow,
                Kind::Profile,
                WINDOW_PROFILE_LABEL,
            ),
            (
                Shortcut::FindProfileSplit(Axis::Columns),
                Kind::Menu,
                SPLIT_RIGHT_PROFILE_LABEL,
            ),
            (
                Shortcut::FindProfileSplit(Axis::Rows),
                Kind::Menu,
                SPLIT_BELOW_PROFILE_LABEL,
            ),
        ] {
            let row = Row {
                id: CommandId::Shortcut(shortcut),
                label: label.into(),
                chord: "F13".into(),
                enabled: true,
            };
            let entry = Entry {
                kind,
                key: label.into(),
                label: label.into(),
            };
            assert_eq!(unique_match(&[row], &entry), Some(0));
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
        let all = CommandResults::window(rows(), vec![], "", false, &pins, &recent, None);
        assert_eq!((all.pinned_count, all.recent_count), (1, 1));
        assert!(matches!(all.rows[0].id, CommandId::UnavailablePin(_)));

        // Hiding the second candidate must not make the first an unambiguous pin.
        let available = CommandResults::window(rows(), vec![], "", true, &pins, &recent, None);
        assert_eq!((available.pinned_count, available.recent_count), (0, 1));
        assert_eq!(available.rows[0].label, "Settings");
        assert_eq!(available.rows[1].id, rename(8).id);
        assert_eq!(available.rows.len(), 2);

        let filtered = CommandResults::window(
            rows(),
            vec![],
            "^rename rnm !unavailable",
            true,
            &pins,
            &recent,
            None,
        );
        assert_eq!((filtered.pinned_count, filtered.recent_count), (0, 0));
        assert_eq!(filtered.rows.len(), 1);
        assert_eq!(filtered.rows[0].id, rename(8).id);
    }

    #[test]
    fn filtered_pins_and_recents_resolve_on_the_full_command_list() {
        let pins = pins();
        let mut recent = RecentActions::default();
        recent.record(&rename(1));
        recent.record(&settings());
        let results = |rows, query, available| {
            CommandResults::window(rows, vec![], query, available, &pins, &recent, None)
        };
        let ambiguous = || vec![rename(2), rename(3), settings()];
        let hidden = results(ambiguous(), "is:pinned is:unavailable", false);
        assert_eq!(hidden.rows.len(), 1);
        assert!(matches!(hidden.rows[0].id, CommandId::UnavailablePin(_)));
        assert!(results(ambiguous(), "is:pinned", true).rows.is_empty());
        let recent = results(ambiguous(), "is:recent", false);
        assert_eq!(recent.rows.len(), 1);
        assert_eq!(recent.rows[0].label, "Settings");
        let both = results(
            vec![rename(4), settings()],
            "is:pinned is:recent is:available",
            false,
        );
        assert_eq!(both.rows.len(), 1);
        assert_eq!(both.rows[0].id, rename(4).id);
        let other = results(vec![rename(4), settings()], "is:recent !is:pinned", false);
        assert_eq!(other.rows[0].label, "Settings");
    }

    #[test]
    fn stateful_pins_keep_the_live_label_id_and_enabled_state() {
        let pins = PinnedActions {
            entries: vec![
                Entry {
                    kind: Kind::Menu,
                    key: "Mute: Off".into(),
                    label: "Mute: Off".into(),
                },
                Entry {
                    kind: Kind::Menu,
                    key: "Notify for long commands".into(),
                    label: "Notify for long commands".into(),
                },
            ],
            error: None,
        };
        for (mute, long_label, long_id, enabled) in [
            (
                "Mute: On",
                "Notify for long commands: Off",
                CommandId::CommandNotification(None, attention::CommandNotification::Long, true),
                true,
            ),
            (
                "Mute: Off",
                "Notify for long commands: On",
                CommandId::CommandNotification(None, attention::CommandNotification::Long, false),
                true,
            ),
            (
                "Mute (select a terminal tab)",
                attention::LONG_COMMANDS,
                CommandId::Menu(attention::LONG_COMMANDS.into()),
                false,
            ),
        ] {
            let mute_id = CommandId::Menu(mute.into());
            let mut rows = vec![
                settings(),
                Row {
                    label: long_label.into(),
                    id: long_id.clone(),
                    enabled,
                    chord: String::new(),
                },
                Row {
                    label: mute.into(),
                    id: mute_id.clone(),
                    enabled,
                    chord: String::new(),
                },
            ];
            pins.add_unavailable(&mut rows);
            assert_eq!(pins.promote(&mut rows), 2);
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0].id, mute_id);
            assert_eq!(rows[0].label, mute);
            assert_eq!(rows[1].id, long_id);
            assert_eq!(rows[1].label, long_label);
            assert_eq!(rows[1].enabled, enabled);
            assert_eq!(pins.selected_state(&rows[1]), Some(true));
        }
    }

    #[test]
    fn automatic_command_pins_keep_distinct_rules_across_state_changes() {
        for (rule, _) in attention::COMMAND_RULES {
            let label = attention::command_rule_label(rule);
            for (state, desired) in [("Off", true), ("On", false)] {
                let text = format!("{label}: {state}");
                assert_eq!(attention::command_toggle(&text), Some((rule, desired)));
                assert_eq!(menu_toggle_identity(&text), Some((Kind::Menu, label)));
                let row = Row {
                    label: text,
                    id: CommandId::CommandNotification(None, rule, desired),
                    enabled: true,
                    chord: String::new(),
                };
                assert_eq!(row.toggle_identity(), Some((Kind::Menu, label)));
            }
        }
    }

    #[test]
    fn ambiguous_toggle_rows_still_get_an_unavailable_pin() {
        let pins = PinnedActions {
            entries: vec![Entry {
                kind: Kind::Menu,
                key: "Mute".into(),
                label: "Mute".into(),
            }],
            error: None,
        };
        let mut rows: Vec<_> = ["Mute: On", "Mute: Off"]
            .into_iter()
            .map(|label| Row {
                id: CommandId::Menu(label.into()),
                label: label.into(),
                chord: String::new(),
                enabled: true,
            })
            .collect();
        pins.add_unavailable(&mut rows);
        assert_eq!(pins.promote(&mut rows), 1);
        assert!(matches!(rows[0].id, CommandId::UnavailablePin(_)));
        assert!(!rows[0].enabled);
    }
}
