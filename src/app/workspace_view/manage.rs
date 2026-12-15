use super::*;
use w11term::workspace::{WorkspaceEntry, WorkspaceFile, WorkspaceIdentity};

mod open_tab;
mod organize;
mod repair;

pub(super) struct Editor {
    original: String,
    entry: WorkspaceEntry,
    name: String,
    mode: Mode,
}

pub(super) enum Panel {
    Saved(Editor),
    New(organize::Creation),
}

impl Panel {
    pub(super) fn export_file(&self) -> Option<WorkspaceFile> {
        let Self::Saved(editor) = self else {
            return None;
        };
        matches!(editor.mode, Mode::Manage)
            .then(|| WorkspaceFile::new(editor.original.clone(), editor.entry.layout.clone()))
    }

    pub(super) fn saved_workspace(&self) -> Option<(&str, &WorkspaceIdentity)> {
        let Self::Saved(editor) = self else {
            return None;
        };
        matches!(editor.mode, Mode::Manage).then_some((&editor.original, &editor.entry.identity))
    }
}

enum Mode {
    Manage,
    Organize(organize::Draft),
    OpenTab(open_tab::Draft),
    ConfirmRemoval,
    Duplicate(String),
    Repair(repair::Draft),
}

enum Change {
    Rename(String),
    Duplicate(String),
    Remove,
}

#[derive(Clone)]
pub enum Action {
    New,
    Open(String),
    OrganizeTabs,
    EditTabs(organize::Command),
    ReviewTab,
    SelectTab(Arc<()>, Option<usize>),
    SkipCommands(Arc<()>, bool),
    OpenTab(Arc<()>),
    Name(String),
    Rename,
    ReviewDuplicate,
    CopyName(String),
    SaveCopy,
    ReviewRepair,
    SelectReplacement(String, Option<usize>),
    ApplyRepair,
    ReviewRemoval,
    Cancel,
    Remove,
    Back,
}

impl WorkspacePage {
    pub(in crate::app) fn has_tab_changes(&self) -> bool {
        self.editor.as_ref().is_some_and(|panel| match panel {
            Panel::Saved(editor) => {
                matches!(&editor.mode, Mode::Organize(draft) if draft.changed(&editor.entry))
            }
            Panel::New(creation) => creation.changed(),
        })
    }

    pub(super) fn keep_tab_changes(&mut self) -> bool {
        if self.has_tab_changes() {
            self.status = "Save or cancel your tab changes before leaving this editor.".into();
            return true;
        }
        false
    }

    pub(super) fn manage(
        &mut self,
        action: Action,
        profiles: &std::path::Path,
        counts: BTreeMap<String, usize>,
    ) {
        if matches!(self.editor, Some(Panel::New(_))) || matches!(action, Action::New) {
            self.create_layout(action, profiles, counts);
            return;
        }
        if let Some(Panel::Saved(editor)) = &mut self.editor
            && let Mode::Organize(draft) = &mut editor.mode
        {
            if let Action::EditTabs(command) = action {
                match draft.update(
                    command,
                    organize::Base::Saved(&editor.original, &editor.entry),
                    profiles,
                    counts,
                ) {
                    Ok(organize::Outcome::Ignored) => {}
                    Ok(organize::Outcome::Changed) => self.status.clear(),
                    Ok(organize::Outcome::Cancel) => {
                        self.status.clear();
                        editor.mode = Mode::Manage;
                    }
                    Ok(organize::Outcome::Saved) => {
                        let name = editor.original.clone();
                        self.editor = None;
                        self.reload_workspaces();
                        if self.status.is_empty() {
                            self.status = format!("Updated tabs in {name}");
                        }
                    }
                    Err(error) => self.status = format!("{error:#}"),
                }
            }
            return;
        }
        match action {
            Action::Open(name) if !self.switching => {
                self.status.clear();
                match WorkspaceStore::open().and_then(|store| store.entry(&name)) {
                    Ok(entry) => {
                        self.editor = Some(Panel::Saved(Editor {
                            original: name.clone(),
                            name,
                            entry,
                            mode: Mode::Manage,
                        }));
                    }
                    Err(error) => self.status = format!("{error:#}"),
                }
            }
            Action::Open(_) => {}
            Action::Back => {
                self.editor = None;
                self.reload_workspaces();
            }
            action => {
                let Some(Panel::Saved(editor)) = &mut self.editor else {
                    return;
                };
                self.status.clear();
                let change = match action {
                    Action::Name(name) if matches!(editor.mode, Mode::Manage) => {
                        editor.name = name;
                        return;
                    }
                    Action::OrganizeTabs
                        if matches!(editor.mode, Mode::Manage) && !self.transfer.pending() =>
                    {
                        editor.mode = Mode::Organize(organize::Draft::new(&editor.entry.layout));
                        return;
                    }
                    Action::ReviewTab if matches!(editor.mode, Mode::Manage) => {
                        let layout = &editor.entry.layout;
                        editor.mode = Mode::OpenTab(open_tab::Draft::new(
                            layout,
                            layout.active_tab,
                            profiles,
                        ));
                        return;
                    }
                    Action::SelectTab(ticket, Some(index)) => {
                        if let Mode::OpenTab(draft) = &mut editor.mode {
                            draft.select(&ticket, &editor.entry.layout, index, profiles);
                        }
                        return;
                    }
                    Action::SkipCommands(ticket, skip) => {
                        if let Mode::OpenTab(draft) = &mut editor.mode {
                            draft.skip_commands(&ticket, skip);
                        }
                        return;
                    }
                    Action::ReviewDuplicate if matches!(editor.mode, Mode::Manage) => {
                        editor.mode =
                            Mode::Duplicate(copy_name(&editor.original, &self.workspaces));
                        return;
                    }
                    Action::CopyName(name) => {
                        if let Mode::Duplicate(current) = &mut editor.mode {
                            *current = name;
                        }
                        return;
                    }
                    Action::ReviewRemoval if matches!(editor.mode, Mode::Manage) => {
                        editor.mode = Mode::ConfirmRemoval;
                        return;
                    }
                    Action::ReviewRepair if matches!(editor.mode, Mode::Manage) => {
                        match repair::Draft::load(&editor.entry.layout, profiles) {
                            Ok(Some(draft)) => editor.mode = Mode::Repair(draft),
                            Ok(None) => {
                                self.status = "All saved SSH profiles are available.".into()
                            }
                            Err(error) => self.status = format!("{error:#}"),
                        }
                        return;
                    }
                    Action::SelectReplacement(name, index) => {
                        if let Mode::Repair(draft) = &mut editor.mode {
                            draft.select(name, index);
                        }
                        return;
                    }
                    Action::ApplyRepair if let Mode::Repair(draft) = &editor.mode => {
                        match draft.apply(&editor.original, &editor.entry, profiles) {
                            Ok(remaining) => {
                                let mut status =
                                    format!("Saved repaired layout {}", editor.original);
                                if remaining != 0 {
                                    status.push_str(". Some SSH profiles still need replacements.");
                                }
                                self.editor = None;
                                self.reload_workspaces();
                                if self.status.is_empty() {
                                    self.status = status;
                                }
                            }
                            Err(error) => self.status = format!("{error:#}"),
                        }
                        return;
                    }
                    Action::Cancel => {
                        editor.mode = Mode::Manage;
                        return;
                    }
                    Action::Rename if matches!(editor.mode, Mode::Manage) => {
                        Change::Rename(editor.name.trim().to_owned())
                    }
                    Action::SaveCopy if let Mode::Duplicate(name) = &editor.mode => {
                        Change::Duplicate(name.trim().to_owned())
                    }
                    Action::Remove if matches!(editor.mode, Mode::ConfirmRemoval) => Change::Remove,
                    _ => return,
                };
                let result = WorkspaceStore::open().and_then(|store| match &change {
                    Change::Rename(name) => store.rename(&editor.original, name, &editor.entry),
                    Change::Duplicate(name) => {
                        store.duplicate(&editor.original, name, &editor.entry)
                    }
                    Change::Remove => store.remove(&editor.original, &editor.entry),
                });
                match result {
                    Ok(_) => {
                        let updates_entered_name = self.name.trim() == editor.original;
                        let status = match change {
                            Change::Rename(name) => {
                                if updates_entered_name {
                                    self.name = name.clone();
                                }
                                self.query.clear();
                                format!("Renamed {} to {name}", editor.original)
                            }
                            Change::Duplicate(name) => {
                                self.query.clear();
                                format!("Duplicated {} as {name}", editor.original)
                            }
                            Change::Remove => {
                                if updates_entered_name {
                                    self.name.clear();
                                }
                                format!("Removed saved workspace {}", editor.original)
                            }
                        };
                        self.editor = None;
                        self.reload_workspaces();
                        if self.status.is_empty() {
                            self.status = status;
                        }
                    }
                    Err(error) => self.status = format!("{error:#}"),
                }
            }
        }
    }
}

fn tab_labels(layout: &Workspace) -> impl Iterator<Item = String> + '_ {
    layout.tabs.iter().enumerate().map(|(i, tab)| {
        let label = tab
            .title
            .as_ref()
            .map(|title| title.as_str())
            .or_else(|| match &tab.layout {
                SavedLayout::Leaf(pane) => pane.source.profile_name(),
                _ => None,
            });
        let title = label.map_or_else(String::new, |title| {
            format!(" · {}", review::visible_text(title))
        });
        let count = tab.layout.pane_count();
        let noun = if count == 1 { "pane" } else { "panes" };
        format!("Tab {}{title} · {count} {noun}", i + 1)
    })
}

fn copy_name(source: &str, workspaces: &search::Index) -> String {
    let base = format!("{source} copy");
    if !workspaces.contains_key(&base) {
        return base;
    }
    (2..)
        .map(|number| format!("{base} {number}"))
        .find(|name| !workspaces.contains_key(name))
        .expect("finite workspace catalog")
}

pub(super) fn view(
    id: TabId,
    page: &WorkspacePage,
    panel: &Panel,
    catalog: &Profiles,
    context: &ViewContext<TerminalApp>,
) -> View {
    let editor = match panel {
        Panel::New(creation) => return creation.view(id, page, context),
        Panel::Saved(editor) => editor,
    };
    let click = |action: Action| {
        context.callback(move |_| Message::Workspace(WorkspaceAction::Manage(id, action.clone())))
    };
    let heading = TextBlock::new()
        .font_size(24.0)
        .text_wrapping(TextWrapping::Wrap);
    let buttons = StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(8.0);
    let panel = StackPanel::new()
        .margin(24.0)
        .spacing(12.0)
        .max_width(550.0)
        .horizontal_alignment(HorizontalAlignment::Left);
    let status = TextBlock::new()
        .text(&page.status)
        .text_wrapping(TextWrapping::Wrap);
    let content = match &editor.mode {
        Mode::Organize(draft) => {
            return draft.view(
                id,
                organize::Base::Saved(&editor.original, &editor.entry),
                page,
                context,
            );
        }
        Mode::OpenTab(draft) => return draft.view(id, editor, &page.status, context),
        Mode::Repair(draft) => return draft.view(id, &editor.original, &page.status, context),
        Mode::ConfirmRemoval => panel.children((
            heading.text(format!("Remove saved workspace {}?", editor.original)),
            TextBlock::new()
                .text("This removes the saved layout. Open windows and their sessions stay open.")
                .text_wrapping(TextWrapping::Wrap),
            buttons.children((
                Button::new()
                    .on_click(click(Action::Cancel))
                    .content("Cancel"),
                Button::new()
                    .on_click(click(Action::Remove))
                    .content("Remove workspace"),
            )),
            status,
        )),
        Mode::Duplicate(name) => panel.children((
            heading.text(format!("Duplicate saved workspace {}", editor.original)),
            TextBox::new()
                .width(340.0)
                .horizontal_alignment(HorizontalAlignment::Left)
                .automation_name("Workspace copy name")
                .text(name)
                .on_text_changed(context.callback(move |name| {
                    Message::Workspace(WorkspaceAction::Manage(id, Action::CopyName(name)))
                })),
            buttons.children((
                Button::new()
                    .on_click(click(Action::Cancel))
                    .content("Cancel"),
                Button::new()
                    .is_enabled(!name.trim().is_empty() && name.trim() != editor.original)
                    .on_click(click(Action::SaveCopy))
                    .content("Save workspace copy"),
            )),
            status,
        )),
        Mode::Manage => {
            let name = editor.name.trim();
            let opens_at_startup =
                catalog.startup_workspace.as_ref() == Some(&editor.entry.identity);
            let identity = editor.entry.identity.clone();
            let pinned = catalog.pinned_workspaces.contains(&identity);
            panel.children((
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                    .column_spacing(8.0)
                    .children((
                        heading.text(format!("Manage workspace {}", editor.original)),
                        HyperlinkButton::new()
                            .grid_column(1)
                            .is_enabled(!page.transfer.pending())
                            .on_click(click(Action::ReviewTab))
                            .content("Open one tab…"),
                        HyperlinkButton::new()
                            .grid_column(2)
                            .is_enabled(!page.transfer.pending())
                            .on_click(click(Action::OrganizeTabs))
                            .content("Organize tabs…"),
                    )),
                TextBox::new()
                    .width(340.0)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .automation_name("New workspace name")
                    .text(&editor.name)
                    .on_text_changed(context.callback(move |name| {
                        Message::Workspace(WorkspaceAction::Manage(id, Action::Name(name)))
                    })),
                buttons.children((
                    Button::new()
                        .is_enabled(!name.is_empty() && name != editor.original)
                        .on_click(click(Action::Rename))
                        .content("Rename workspace"),
                    Button::new()
                        .automation_name("Duplicate saved workspace")
                        .on_click(click(Action::ReviewDuplicate))
                        .content("Duplicate…"),
                    Button::new()
                        .on_click(click(Action::ReviewRemoval))
                        .content("Remove saved workspace…"),
                )),
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .is_enabled(!page.transfer.pending())
                            .on_click(context.callback(move |_| {
                                Message::Workspace(WorkspaceAction::Transfer(
                                    id,
                                    transfer::Action::Export,
                                ))
                            }))
                            .content("Export workspace…"),
                        Button::new()
                            .is_enabled(!page.transfer.pending())
                            .on_click(context.callback(move |_| {
                                Message::Workspace(WorkspaceAction::Transfer(
                                    id,
                                    transfer::Action::CreateShortcut,
                                ))
                            }))
                            .content("Save Windows shortcut…"),
                        Button::new()
                            .on_click(context.callback(move |_| {
                                Message::Workspace(WorkspaceAction::SetPin(
                                    id,
                                    identity.clone(),
                                    !pinned,
                                ))
                            }))
                            .content(if pinned {
                                "Unpin workspace"
                            } else {
                                "Pin workspace"
                            }),
                    )),
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .on_click(click(Action::ReviewRepair))
                            .content("Repair SSH profiles…"),
                        Button::new()
                            .on_click(context.callback(move |_| {
                                Message::Workspace(WorkspaceAction::SetStartup(
                                    id,
                                    !opens_at_startup,
                                ))
                            }))
                            .content(if opens_at_startup {
                                "Stop opening at startup"
                            } else {
                                "Start with this workspace"
                            }),
                        Button::new().on_click(click(Action::Back)).content("Back"),
                    )),
                status,
            ))
        }
    };
    ScrollViewer::new().content(content)
}
