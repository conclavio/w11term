use super::*;
use std::cell::OnceCell;
use w11term::workspace::WorkspaceEntry;

pub enum Action {
    Create(String),
    Review(String),
    ExpandSaved(bool),
    ExpandReplacement(bool),
    Replace,
    Cancel,
}

pub(super) struct Replacement {
    name: String,
    saved: WorkspaceEntry,
    proposed: Workspace,
    changes: String,
    saved_details: LayoutDetails,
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
            Action::Create(name) => self.prepare_workspace_save(id, name, false),
            Action::Review(name) => self.prepare_workspace_save(id, name, true),
            Action::ExpandSaved(expanded) | Action::ExpandReplacement(expanded) => {
                if let Some(replacement) = self
                    .workspace_page_mut(id)
                    .and_then(|page| page.replacement.as_mut())
                {
                    let details = if matches!(action, Action::ExpandSaved(_)) {
                        &mut replacement.saved_details
                    } else {
                        &mut replacement.proposed_details
                    };
                    details.expanded = expanded;
                }
            }
            Action::Replace => {
                if let Some(replacement) = self
                    .workspace_page_mut(id)
                    .and_then(|page| page.replacement.take())
                {
                    self.persist_workspace(
                        id,
                        &replacement.name,
                        &replacement.proposed,
                        Some(&replacement.saved),
                    );
                }
            }
            Action::Cancel => {
                if let Some(page) = self.workspace_page_mut(id) {
                    page.replacement = None;
                }
            }
        }
    }

    fn prepare_workspace_save(&mut self, id: TabId, name: String, review_existing: bool) {
        if !self.workspace_page_mut(id).is_some_and(|page| {
            !page.switching
                && page.startup.is_none()
                && page.editor.is_none()
                && page.replacement.is_none()
                && page.name.trim() == name
        }) {
            return;
        }
        let result = self.capture_workspace().and_then(|layout| {
            let saved = review_existing
                .then(|| WorkspaceStore::open()?.entry(&name))
                .transpose()?;
            Ok((layout, saved))
        });
        match result {
            Ok((proposed, Some(saved))) => {
                if let Some(page) = self.workspace_page_mut(id) {
                    page.status.clear();
                    page.replacement = Some(Replacement {
                        changes: review::changes(&saved.layout, &proposed),
                        saved_details: LayoutDetails::new(&saved.layout),
                        proposed_details: LayoutDetails::new(&proposed),
                        name,
                        saved,
                        proposed,
                    });
                }
            }
            Ok((layout, None)) => self.persist_workspace(id, &name, &layout, None),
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
    ScrollViewer::new().content(
        StackPanel::new()
            .margin(24.0)
            .max_width(570.0)
            .spacing(14.0)
            .horizontal_alignment(HorizontalAlignment::Left)
            .children((
                TextBlock::new()
                    .text(format!("Replace saved workspace {}?", replacement.name))
                    .font_size(24.0)
                    .text_wrapping(TextWrapping::Wrap),
                TextBlock::new()
                    .text("This updates the layout used on the next open. Live sessions keep running.")
                    .text_wrapping(TextWrapping::Wrap),
                TextBlock::new()
                    .text(&replacement.changes)
                    .text_wrapping(TextWrapping::Wrap),
                layout_summary(
                    "Saved layout",
                    &replacement.saved.layout,
                    &replacement.saved_details,
                    expansion(&replacement.saved_details, Action::ExpandSaved),
                ),
                layout_summary(
                    "Replacement layout",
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
                                Message::Workspace(WorkspaceAction::Save(id, Action::Cancel))
                            }))
                            .content("Cancel"),
                        Button::new()
                            .on_click(context.callback(move |_| {
                                Message::Workspace(WorkspaceAction::Save(id, Action::Replace))
                            }))
                            .content("Replace saved workspace"),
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
