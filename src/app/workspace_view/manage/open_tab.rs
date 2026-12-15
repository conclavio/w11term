use super::*;
use std::path::Path;

/// Bind each Open action to the exact selection, including its resolved SSH profiles.
pub(super) struct Draft {
    index: usize,
    ticket: Arc<()>,
    launch: Result<WorkspaceLaunch, String>,
    skip: bool,
}

/// Transform only the resolved copy. Directory-only launches are ordinary
/// interactive shells. Without a directory the profile supplies the shell.
fn without_commands(layout: &mut SavedLayout) {
    match layout {
        SavedLayout::Split { first, second, .. } => {
            without_commands(first);
            without_commands(second);
        }
        SavedLayout::Leaf(pane) => {
            if let SavedSource::Startup { connection, launch } = &mut pane.source {
                if launch.directory.is_empty() {
                    pane.source = (**connection).clone();
                } else {
                    launch.command.clear();
                }
            }
        }
    }
}

fn resolve(layout: &Workspace, index: usize, profiles: &Path) -> anyhow::Result<WorkspaceLaunch> {
    let tab = layout
        .tabs
        .get(index)
        .context("The saved tab no longer exists")?;
    // Resolve only the requested subtree. An unrelated missing profile should
    // not prevent the user from rescuing the other tabs in the workspace.
    WorkspaceLaunch::resolve(
        Workspace {
            active_tab: 0,
            tabs: vec![tab.clone()],
        },
        profiles,
    )
}

impl Draft {
    pub(super) fn new(layout: &Workspace, index: usize, profiles: &Path) -> Self {
        Self {
            index,
            ticket: Arc::new(()),
            launch: resolve(layout, index, profiles).map_err(|error| format!("{error:#}")),
            skip: false,
        }
    }

    pub(super) fn select(
        &mut self,
        ticket: &Arc<()>,
        layout: &Workspace,
        index: usize,
        profiles: &Path,
    ) {
        if Arc::ptr_eq(ticket, &self.ticket) && index != self.index && index < layout.tabs.len() {
            let skip = self.skip;
            *self = Self::new(layout, index, profiles);
            self.skip = skip;
        }
    }

    fn has_commands(&self) -> bool {
        self.launch.as_ref().is_ok_and(|plan| {
            plan.layout.tabs[0].layout.panes().any(|pane| {
                matches!(&pane.source, SavedSource::Startup { launch, .. } if !launch.command.is_empty())
            })
        })
    }

    pub(super) fn skip_commands(&mut self, ticket: &Arc<()>, skip: bool) {
        if Arc::ptr_eq(&self.ticket, ticket) && self.skip != skip && self.has_commands() {
            self.skip = skip;
            // A pending click on the previous preview cannot run its commands.
            self.ticket = Arc::new(());
        }
    }

    fn check(
        &self,
        editor: &Editor,
        current: &WorkspaceEntry,
        profiles: &Path,
    ) -> anyhow::Result<WorkspaceLaunch> {
        anyhow::ensure!(
            editor.entry == *current,
            "The saved workspace changed. Reopen Manage to review it again."
        );
        let mut launch = resolve(&current.layout, self.index, profiles)?;
        anyhow::ensure!(
            self.launch.as_ref().ok() == Some(&launch),
            "A profile changed. Reopen the tab preview to review the new settings."
        );
        if self.skip {
            without_commands(&mut launch.layout.tabs[0].layout);
        }
        Ok(launch)
    }

    pub(super) fn view(
        &self,
        id: TabId,
        editor: &Editor,
        status: &str,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let select = self.ticket.clone();
        let open = self.ticket.clone();
        let tabs = editor.entry.layout.tabs.iter().enumerate().map(|(i, tab)| {
            let title = tab.title.as_ref().map_or_else(String::new, |title| {
                format!(" · {}", review::visible_text(title.as_str()))
            });
            let count = tab.layout.pane_count();
            let noun = if count == 1 { "pane" } else { "panes" };
            format!("Tab {}{title} · {count} {noun}", i + 1)
        });
        let details = match &self.launch {
            Ok(launch) => review::selected_tab(self.index, launch),
            Err(error) => review::visible_text(error),
        };
        let commands =
            if self.has_commands() {
                let ticket = self.ticket.clone();
                StackPanel::new().spacing(4.0).children((
                CheckBox::new()
                    .is_checked(self.skip)
                    .on_is_checked_changed(context.callback(move |enabled| {
                        Message::Workspace(WorkspaceAction::Manage(
                            id, Action::SkipCommands(ticket.clone(), enabled),
                        ))
                    }))
                    .content("Skip SSH startup commands"),
                TextBlock::new().text(if self.skip {
                    "SSH shells keep their starting directories. Other programs still start."
                } else {
                    "The saved SSH commands will run when you open this tab."
                }).text_wrapping(TextWrapping::Wrap),
            ))
            } else {
                View::empty()
            };
        ScrollViewer::new().content(
            StackPanel::new()
                .margin(24.0)
                .spacing(12.0)
                .max_width(610.0)
                .horizontal_alignment(HorizontalAlignment::Left)
                .children((
                    TextBlock::new()
                        .font_size(24.0)
                        .text(format!("Open one tab from {}", review::visible_text(&editor.original)))
                        .text_wrapping(TextWrapping::Wrap),
                    ComboBox::new()
                        .automation_name("Saved workspace tab")
                        .max_width(550.0)
                        .items_source(tabs)
                        .selected_index(Some(self.index))
                        .on_selection_changed(context.callback(move |index| {
                            Message::Workspace(WorkspaceAction::Manage(
                                id, Action::SelectTab(select.clone(), index),
                            ))
                        })),
                    TextBlock::new()
                        .text("Only this tab opens in the current window. The saved workspace stays unchanged.")
                        .text_wrapping(TextWrapping::Wrap),
                    TextBlock::new()
                        .text(details)
                        .is_text_selection_enabled(true)
                        .text_wrapping(TextWrapping::Wrap),
                    commands,
                    TextBlock::new().text(review::visible_text(status)).text_wrapping(TextWrapping::Wrap),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .on_click(context.callback(move |_| {
                                    Message::Workspace(WorkspaceAction::Manage(id, Action::Cancel))
                                }))
                                .content("Cancel"),
                            Button::new()
                                .is_enabled(self.launch.is_ok())
                                .on_click(context.callback(move |_| {
                                    Message::Workspace(WorkspaceAction::Manage(id, Action::OpenTab(open.clone())))
                                }))
                                .content("Open selected tab"),
                        )),
                )),
        )
    }
}

impl TerminalApp {
    pub(in crate::app::workspace_view) fn open_saved_workspace_tab(
        &mut self,
        id: TabId,
        ticket: &Arc<()>,
        context: &ComponentContext<Self>,
    ) {
        let profiles = self.store.path().to_owned();
        if self.tabs.active_id() != Some(id) {
            return;
        }
        let Some(page) = self.workspace_page_mut(id) else {
            return;
        };
        if page.switching
            || page.transfer.pending()
            || page.transfer.review.is_some()
            || page.replacement.is_some()
        {
            return;
        }
        let Some(editor) = &mut page.editor else {
            return;
        };
        let Mode::OpenTab(draft) = &editor.mode else {
            return;
        };
        if !Arc::ptr_eq(&draft.ticket, ticket) || draft.launch.is_err() {
            return;
        }
        let result = WorkspaceStore::open()
            .and_then(|store| store.entry(&editor.original))
            .and_then(|current| draft.check(editor, &current, &profiles));
        match result {
            Ok(launch) => {
                editor.mode = Mode::Manage;
                page.status.clear();
                let preferences = self.appearance.read().unwrap().pane_preferences();
                append_resolved_workspace(
                    &mut self.tabs,
                    &launch.layout,
                    launch.sources,
                    preferences,
                );
                self.sync_selection(context);
                self.activate(context);
            }
            Err(error) => page.status = format!("{error:#}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::pane_layout::{Axis, Layout};

    fn entry(layout: Workspace) -> Editor {
        Editor {
            original: "Desk".into(),
            name: "Desk".into(),
            mode: Mode::Manage,
            entry: WorkspaceEntry {
                identity: WorkspaceIdentity::Legacy("Desk".into()),
                layout,
            },
        }
    }

    #[test]
    fn skip_is_bound_to_the_preview_and_removes_only_ssh_commands_in_the_opened_split() {
        let temp = tempfile::tempdir().unwrap();
        let profiles = temp.path().join("profiles.json");
        let ssh: SshOptions = serde_json::from_value(serde_json::json!({
            "host": "build.test", "user": "ops", "auth": "none"
        }))
        .unwrap();
        let connection = SavedSource::Ssh(Box::new(ssh.clone()));
        let mut split = Layout::Leaf(1);
        assert!(split.split(1, 2, Axis::Columns));
        assert!(split.split(2, 3, Axis::Rows));
        let layout = Workspace::capture([(&split, 1), (&Layout::Leaf(4), 4)], 0, |id| {
            if id >= 3 {
                return Ok(SavedSource::Demo);
            }
            Ok(SavedSource::Startup {
                connection: Box::new(connection.clone()),
                launch: SshStartup::new(
                    &ssh,
                    if id == 1 {
                        "/srv/repo".into()
                    } else {
                        String::new()
                    },
                    "make".into(),
                )?,
            })
        })
        .unwrap();
        let editor = entry(layout);
        let saved = &editor.entry.layout;
        let mut draft = Draft::new(saved, 0, &profiles);
        let normal = draft.ticket.clone();
        assert!(draft.has_commands() && !draft.skip);
        draft.skip_commands(&normal, true);
        assert!(!Arc::ptr_eq(&normal, &draft.ticket));
        draft.skip_commands(&normal, false);
        assert!(draft.skip);
        let plan = draft.check(&editor, &editor.entry, &profiles).unwrap();
        let panes: Vec<_> = plan.layout.tabs[0].layout.panes().collect();
        assert!(
            matches!(&panes[0].source, SavedSource::Startup { launch, .. }
            if launch.command.is_empty() && launch.directory == "/srv/repo")
        );
        assert_eq!(panes[1].source, connection);
        assert_eq!(panes[2].source, SavedSource::Demo);
        assert!(draft.has_commands());
        draft.select(&draft.ticket.clone(), saved, 1, &profiles);
        assert!(!draft.has_commands());
        draft.select(&draft.ticket.clone(), saved, 0, &profiles);
        assert!(draft.skip);
        draft.skip_commands(&draft.ticket.clone(), false);
        let plan = draft.check(&editor, &editor.entry, &profiles).unwrap();
        assert_eq!(plan.layout.tabs[0], saved.tabs[0]);
        assert!(
            matches!(&plan.layout.tabs[0].layout.panes().next().unwrap().source,
            SavedSource::Startup { launch, .. } if launch.command == "make")
        );
    }

    #[test]
    fn a_split_survives_an_unrelated_missing_profile_and_stale_selection_events() {
        let temp = tempfile::tempdir().unwrap();
        let profiles = temp.path().join("profiles.json");
        let mut split = Layout::Leaf(2);
        assert!(split.split(2, 3, Axis::Columns));
        let mut layout = Workspace::capture([(&Layout::Leaf(1), 1), (&split, 3)], 0, |id| {
            Ok(if id == 1 {
                SavedSource::SavedProfile("missing".into())
            } else {
                SavedSource::Demo
            })
        })
        .unwrap();
        layout.tabs[1].pinned = true;
        let editor = entry(layout);
        let saved = &editor.entry.layout;
        let mut draft = Draft::new(saved, 0, &profiles);
        assert!(draft.launch.is_err());
        let old = draft.ticket.clone();
        draft.select(&old, saved, 1, &profiles);
        draft.select(&old, saved, 0, &profiles);
        assert!(!Arc::ptr_eq(&draft.ticket, &old));
        let launch = draft.check(&editor, &editor.entry, &profiles).unwrap();
        assert_eq!(launch.layout.active_tab, 0);
        assert_eq!(launch.layout.tabs, saved.tabs[1..]);
        assert_eq!(launch.sources.keys().copied().collect::<Vec<_>>(), [2, 3]);
        let mut changed = editor.entry.clone();
        changed.layout.tabs[1].pinned = false;
        assert!(draft.check(&editor, &changed, &profiles).is_err());
        changed = editor.entry.clone();
        changed.identity = WorkspaceIdentity::Legacy("New desk".into());
        assert!(draft.check(&editor, &changed, &profiles).is_err());
    }

    #[test]
    fn the_preview_shows_the_resolved_destination_and_rejects_a_changed_profile() {
        let temp = tempfile::tempdir().unwrap();
        let profiles = temp.path().join("profiles.json");
        let write = |host: &str| {
            let data = serde_json::json!({"profiles": {"Build": {"host": host, "user": "ops", "auth": "none"}}});
            std::fs::write(&profiles, data.to_string()).unwrap();
        };
        let editor = entry(
            Workspace::capture([(&Layout::Leaf(1), 1)], 0, |_| {
                Ok(SavedSource::SavedProfile("Build".into()))
            })
            .unwrap(),
        );
        write("a.test");
        let draft = Draft::new(&editor.entry.layout, 0, &profiles);
        let launch = draft.check(&editor, &editor.entry, &profiles).unwrap();
        assert!(review::selected_tab(0, &launch).contains("SSH profile Build · ops@a.test:22"));
        write("b.test");
        assert!(draft.check(&editor, &editor.entry, &profiles).is_err());
    }
}
