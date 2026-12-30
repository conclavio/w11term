use super::*;
use std::cell::OnceCell;
use w11term::workspace::WorkspaceEntry;

mod folders;

pub enum Action {
    Create(String),
    Review(String),
    ReviewFolders { name: String, existing: bool },
    ExpandSaved(bool),
    ExpandReplacement(bool),
    Confirm(Arc<()>),
    Cancel(Arc<()>),
}

pub(super) struct Replacement {
    token: Arc<()>,
    name: String,
    saved: Option<(WorkspaceEntry, LayoutDetails)>,
    proposed: Workspace,
    changes: String,
    folders: Option<folders::Review>,
    proposed_details: LayoutDetails,
}

struct LayoutDetails {
    text: String,
    expanded: bool,
    on_expanded: OnceCell<Callback<bool>>,
}

impl LayoutDetails {
    fn new(layout: &Workspace) -> Self {
        Self {
            text: review::summarize(layout),
            expanded: false,
            on_expanded: OnceCell::new(),
        }
    }
}

impl TerminalApp {
    pub(super) fn save_workspace(&mut self, id: TabId, action: Action) {
        match action {
            Action::Create(name) => self.prepare_workspace_save(id, name, false, false),
            Action::Review(name) => self.prepare_workspace_save(id, name, true, false),
            Action::ReviewFolders { name, existing } => {
                self.prepare_workspace_save(id, name, existing, true)
            }
            Action::ExpandSaved(expanded) | Action::ExpandReplacement(expanded) => {
                if let Some(replacement) = self
                    .workspace_page_mut(id)
                    .and_then(|page| page.replacement.as_mut())
                {
                    let details = if matches!(action, Action::ExpandSaved(_)) {
                        let Some((_, details)) = &mut replacement.saved else {
                            return;
                        };
                        details
                    } else {
                        &mut replacement.proposed_details
                    };
                    details.expanded = expanded;
                }
            }
            Action::Confirm(ref token) | Action::Cancel(ref token) => {
                if self.tabs.active_id() != Some(id) {
                    return;
                }
                if let Some(review) = self.workspace_page_mut(id).and_then(|page| {
                    page.replacement
                        .take_if(|review| Arc::ptr_eq(&review.token, token))
                }) {
                    if matches!(action, Action::Cancel(_)) {
                        return;
                    }
                    // Recheck the frozen launch recipes against the current profile catalog.
                    // Never sample the live panes a second time on confirmation.
                    if let Some(folders) = &review.folders
                        && let Err(error) = folders.validate(&review.proposed, &self.store)
                    {
                        if let Some(page) = self.workspace_page_mut(id) {
                            page.status = format!("Workspace not saved. {error:#}");
                        }
                        return;
                    }
                    self.persist_workspace(
                        id,
                        &review.name,
                        &review.proposed,
                        review.saved.as_ref().map(|(entry, _)| entry),
                    );
                }
            }
        }
    }

    fn prepare_workspace_save(
        &mut self,
        id: TabId,
        name: String,
        review_existing: bool,
        current_folders: bool,
    ) {
        if self.tabs.active_id() != Some(id)
            || name.is_empty()
            || !self.workspace_page_mut(id).is_some_and(|page| {
                !page.switching
                    && !page.transfer.pending()
                    && page.transfer.review.is_none()
                    && page.startup.is_none()
                    && page.editor.is_none()
                    && page.replacement.is_none()
                    && page.name.trim() == name
            })
        {
            return;
        }
        let capture = if current_folders {
            self.capture_workspace_folders()
                .map(|(layout, notes)| (layout, Some(notes)))
        } else {
            self.capture_workspace().map(|layout| (layout, None))
        };
        let result = capture.and_then(|(layout, folders)| {
            let saved = review_existing
                .then(|| WorkspaceStore::open()?.entry(&name))
                .transpose()?;
            Ok((layout, saved, folders))
        });
        match result {
            Ok((layout, None, None)) => self.persist_workspace(id, &name, &layout, None),
            Ok((proposed, saved, folders)) => {
                if let Some(page) = self.workspace_page_mut(id) {
                    page.status.clear();
                    page.replacement = Some(Replacement {
                        token: Arc::new(()),
                        changes: saved.as_ref().map_or_else(
                            || "New workspace".to_owned(),
                            |entry| review::changes(&entry.layout, &proposed),
                        ),
                        folders,
                        proposed_details: LayoutDetails::new(&proposed),
                        name,
                        saved: saved.map(|entry| {
                            let details = LayoutDetails::new(&entry.layout);
                            (entry, details)
                        }),
                        proposed,
                    });
                }
            }
            Err(error) => {
                if let Some(page) = self.workspace_page_mut(id) {
                    page.reload_workspaces();
                    page.status = format!("{error:#}");
                }
            }
        }
    }

    fn persist_workspace(
        &mut self,
        id: TabId,
        name: &str,
        layout: &Workspace,
        expected: Option<&WorkspaceEntry>,
    ) {
        let result = crate::workspace_window::save(
            name,
            self.store.path(),
            layout,
            expected,
            &self._control,
            self.registry.window_id(),
        );
        if let Some(page) = self.workspace_page_mut(id) {
            page.status = match result {
                Ok(identity) => {
                    page.workspaces
                        .insert(name.to_owned(), search::Metadata::new(identity, layout));
                    if expected.is_some() {
                        format!("Updated {name}")
                    } else {
                        format!("Saved {name}")
                    }
                }
                Err(error) => {
                    page.reload_workspaces();
                    format!("{error:#}")
                }
            };
        }
    }
}

pub(super) fn view(
    id: TabId,
    replacement: &Replacement,
    context: &ViewContext<TerminalApp>,
) -> View {
    let expansion = |details: &LayoutDetails, action: fn(bool) -> Action| {
        details
            .on_expanded
            .get_or_init(|| {
                // Retain native expansion events across background terminal redraws.
                context.callback(move |expanded| {
                    Message::Workspace(WorkspaceAction::Save(id, action(expanded)))
                })
            })
            .clone()
    };
    let cancel = replacement.token.clone();
    let confirm = replacement.token.clone();
    let updating = replacement.saved.is_some();
    let heading = if updating {
        "Replace saved workspace"
    } else {
        "Save workspace"
    };
    let caption = if replacement.folders.is_some() {
        "Review the folders reported by your shells. Saving stores these paths in the workspace file. Live sessions keep running."
    } else {
        "This updates the layout used on the next open. Live sessions keep running."
    };
    ScrollViewer::new().content(
        StackPanel::new()
            .margin(24.0)
            .max_width(570.0)
            .spacing(14.0)
            .horizontal_alignment(HorizontalAlignment::Left)
            .children((
                TextBlock::new()
                    .text(format!("{heading} {}?", replacement.name))
                    .font_size(24.0)
                    .text_wrapping(TextWrapping::Wrap),
                TextBlock::new()
                    .text(caption)
                    .text_wrapping(TextWrapping::Wrap),
                TextBlock::new()
                    .text(&replacement.changes)
                    .text_wrapping(TextWrapping::Wrap),
                replacement
                    .folders
                    .as_ref()
                    .map_or_else(View::empty, |folders| {
                        TextBlock::new()
                            .text(&folders.summary)
                            .is_text_selection_enabled(true)
                            .text_wrapping(TextWrapping::Wrap)
                            .into()
                    }),
                replacement
                    .saved
                    .as_ref()
                    .map_or_else(View::empty, |(entry, details)| {
                        layout_summary(
                            "Saved layout",
                            &entry.layout,
                            details,
                            expansion(details, Action::ExpandSaved),
                        )
                    }),
                layout_summary(
                    if updating {
                        "Replacement layout"
                    } else {
                        "New layout"
                    },
                    &replacement.proposed,
                    &replacement.proposed_details,
                    expansion(&replacement.proposed_details, Action::ExpandReplacement),
                ),
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .on_click(context.callback(move |_| {
                                Message::Workspace(WorkspaceAction::Save(
                                    id,
                                    Action::Cancel(cancel.clone()),
                                ))
                            }))
                            .content("Cancel"),
                        Button::new()
                            .on_click(context.callback(move |_| {
                                Message::Workspace(WorkspaceAction::Save(
                                    id,
                                    Action::Confirm(confirm.clone()),
                                ))
                            }))
                            .content(if updating {
                                "Replace saved workspace"
                            } else {
                                "Save reviewed workspace"
                            }),
                    )),
            )),
    )
}

fn layout_summary(
    label: &str,
    workspace: &Workspace,
    details: &LayoutDetails,
    on_expanded: Callback<bool>,
) -> View {
    fn quantity(count: usize, unit: &str) -> String {
        format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
    }
    let mut panes = 0;
    let rows: Vec<_> = workspace
        .tabs
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            let count = tab.layout.pane_count();
            panes += count;
            let title = tab
                .title
                .as_ref()
                .map(|title| title.as_str())
                .or_else(|| first_leaf(&tab.layout).source.profile_name())
                .map_or_else(|| format!("Tab {}", index + 1), str::to_owned);
            format!("{title} · {}", quantity(count, "pane"))
        })
        .collect();
    let details_label = format!("{label} details");
    StackPanel::new().spacing(4.0).children((
        TextBlock::new()
            .text(format!(
                "{label} · {}, {}",
                quantity(workspace.tabs.len(), "tab"),
                quantity(panes, "pane")
            ))
            .font_size(16.0),
        TextBlock::new()
            .text(rows.join("\n"))
            .text_wrapping(TextWrapping::Wrap),
        Expander::new()
            .automation_name(&details_label)
            .is_expanded(details.expanded)
            .on_is_expanded_changed(on_expanded)
            .slots([
                SlotView::new(ExpanderSlot::Header, TextBlock::new().text(details_label)),
                SlotView::new(
                    ExpanderSlot::Content,
                    TextBlock::new()
                        .text(&details.text)
                        .text_wrapping(TextWrapping::Wrap)
                        .is_text_selection_enabled(true),
                ),
            ]),
    ))
}
