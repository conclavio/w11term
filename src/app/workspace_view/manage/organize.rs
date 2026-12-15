use super::*;

mod create;
mod draft;
mod launch;
mod panes;
mod profile;
pub(super) use create::Base;
pub(in crate::app::workspace_view) use create::Creation;
pub(super) use draft::Draft;

#[cfg(test)]
impl WorkspacePage {
    pub(in crate::app) fn with_tab_changes() -> Self {
        use w11term::pane_layout::Layout;
        let layout =
            Workspace::capture([(&Layout::Leaf(1), 1)], 0, |_| Ok(SavedSource::Demo)).unwrap();
        let mut draft = Draft::new(&layout);
        draft.set_title("Changed".into());
        Self {
            editor: Some(Panel::Saved(Editor {
                name: "Desk".into(),
                original: "Desk".into(),
                entry: WorkspaceEntry {
                    identity: WorkspaceIdentity::Legacy("Desk".into()),
                    layout,
                },
                mode: Mode::Organize(draft),
            })),
            ..Self::default()
        }
    }
}

/// Callbacks belong to the tab that was selected when the controls were rendered.
#[derive(Clone)]
pub struct Command(Arc<()>, Edit);

impl Command {
    pub(in crate::app::workspace_view) fn opens_picker(&self) -> bool {
        matches!(self.1, Edit::Pick(_))
    }
}

#[derive(Clone)]
enum Edit {
    OpenLaunch(Arc<()>),
    Launch(launch::Event),
    NewName(String),
    Pick(profile::Target),
    Profile(profile::Event),
    OpenPanes,
    Pane(panes::Change),
    Select(Option<usize>),
    Title(String),
    Earlier,
    Later,
    Pin,
    Remove,
    MakeActive,
    Reset,
    Save,
    Cancel,
}

pub(super) enum Outcome {
    Ignored,
    Changed,
    Cancel,
    Saved,
}

impl Draft {
    pub(super) fn changed(&self, entry: &WorkspaceEntry) -> bool {
        self.dirty(&entry.layout)
            || self
                .picker
                .as_ref()
                .is_some_and(|picker| picker.has_selection())
            || self
                .panes
                .as_ref()
                .is_some_and(|model| model.dirty(&self.layout.tabs[self.index]))
    }

    pub(super) fn update(
        &mut self,
        Command(ticket, edit): Command,
        base: Base<'_>,
        profiles: &std::path::Path,
        counts: BTreeMap<String, usize>,
    ) -> anyhow::Result<Outcome> {
        if !Arc::ptr_eq(&self.ticket, &ticket) {
            return Ok(Outcome::Ignored);
        }
        if self.picker.is_some() {
            return match edit {
                Edit::Profile(event) => self.update_picker(event, profiles),
                _ => Ok(Outcome::Ignored),
            };
        }
        if self
            .panes
            .as_ref()
            .is_some_and(|model| model.launch.is_some())
        {
            return match edit {
                Edit::Launch(event) => self.update_launch(event, profiles),
                _ => Ok(Outcome::Ignored),
            };
        }
        if let Edit::OpenLaunch(pane) = &edit {
            return self.open_launch(pane, profiles);
        }
        if let Edit::Pick(target) = edit {
            if self.error().is_some() || !target.valid(self.panes.as_deref()) {
                return Ok(Outcome::Ignored);
            }
            self.picker = Some(Box::new(profile::Picker::load(target, profiles, counts)?));
            self.ticket = Arc::new(());
            return Ok(Outcome::Changed);
        }
        if self.panes.is_some() {
            return Ok(match edit {
                Edit::Pane(change) => self.update_panes(change),
                _ => Outcome::Ignored,
            });
        }
        match edit {
            Edit::OpenPanes if self.error().is_none() => {
                self.panes = Some(Box::new(panes::Model::new(&self.layout.tabs[self.index])));
                self.ticket = Arc::new(());
            }
            Edit::OpenLaunch(_)
            | Edit::Launch(_)
            | Edit::NewName(_)
            | Edit::Pick(_)
            | Edit::Profile(_)
            | Edit::OpenPanes
            | Edit::Pane(_) => {
                return Ok(Outcome::Ignored);
            }
            Edit::Select(Some(index)) if index != self.index => self.select(index),
            Edit::Title(text) if text != self.title => self.set_title(text),
            Edit::Select(_) | Edit::Title(_) => return Ok(Outcome::Ignored),
            Edit::Earlier => self.move_up(),
            Edit::Later => self.move_down(),
            Edit::Pin => self.toggle_pin(),
            Edit::Remove => self.remove(),
            Edit::MakeActive => self.make_active(),
            Edit::Reset => *self = Self::new(base.layout()),
            Edit::Cancel => return Ok(Outcome::Cancel),
            Edit::Save => {
                base.save(self, &WorkspaceStore::open()?)?;
                return Ok(Outcome::Saved);
            }
        }
        Ok(Outcome::Changed)
    }

    fn caption(&self, original: &Workspace) -> String {
        let position = self.index + 1;
        let count = self.layout.tabs.len();
        let mut label = format!("Tab {position} of {count}");
        if self.layout.tabs[self.index].pinned {
            label.push_str(" · Pinned");
        }
        if self.layout.active_tab == self.index {
            label.push_str(" · Selected on open");
        } else {
            label.push_str(&format!(" · Opens on tab {}", self.layout.active_tab + 1));
        }
        let delta = original.tabs.len().abs_diff(count);
        if delta > 0 {
            let change = if count > original.tabs.len() {
                "added"
            } else {
                "removed"
            };
            label.push_str(&format!(" · {delta} {change}"));
        }
        label
    }

    pub(super) fn view(
        &self,
        id: TabId,
        base: Base<'_>,
        page: &WorkspacePage,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let status = page.status.as_str();
        if let Some(picker) = &self.picker {
            return picker.view(
                id,
                self.ticket.clone(),
                self.panes.as_ref().map(|model| model.current()),
                status,
                context,
            );
        }
        if let Some(panes) = &self.panes {
            return panes.view(id, self, status, context);
        }
        let ticket = self.ticket.clone();
        let dispatch = move |edit| {
            Message::Workspace(WorkspaceAction::Manage(
                id,
                Action::EditTabs(Command(ticket.clone(), edit)),
            ))
        };
        let click = |edit: Edit| {
            let send = dispatch.clone();
            context.callback(move |_| send(edit.clone()))
        };
        let icon = |label: &str, glyph: &str, enabled, edit| {
            title_tools::button(label)
                .is_enabled(enabled)
                .on_click(click(edit))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(label))
        };
        let tab = &self.layout.tabs[self.index];
        let original = base.layout();
        let name_error = base.name_error(&page.workspaces);
        let mut fields = Vec::new();
        let (heading, save_label, can_save) = match base {
            Base::Saved(name, _) => (
                format!("Organize tabs · {}", review::visible_text(name)),
                "Save tab changes",
                self.dirty(original),
            ),
            Base::New(name, _) => {
                let rename = dispatch.clone();
                fields.push(KeyedView::new(
                    "new-name",
                    TextBox::new()
                        .automation_name("New workspace name")
                        .placeholder_text("New workspace name")
                        .text(name)
                        .on_text_changed(
                            context.callback(move |value| rename(Edit::NewName(value))),
                        ),
                ));
                (
                    "New workspace".into(),
                    "Create workspace",
                    name_error.is_none(),
                )
            }
        };
        let valid = self.error().is_none();
        let changed = self.dirty(original);
        let (pin, glyph) = if tab.pinned {
            ("Unpin saved tab", "\u{e77a}")
        } else {
            ("Pin saved tab", "\u{e718}")
        };
        let select = dispatch.clone();
        let title = dispatch.clone();
        // WinUI clears selection when ItemsSource changes. Replace the picker
        // together with its labels, keeping the title editor and caret mounted.
        let picker = StackPanel::new().keyed_children([KeyedView::new(
            format!(
                "tabs-{:p}-{}",
                Arc::as_ptr(&self.ticket),
                tab.title.as_ref().map_or("", |name| name.as_str())
            ),
            ComboBox::new()
                .automation_name("Tab to edit")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_enabled(valid)
                .items_source(tab_labels(&self.layout))
                .selected_index(Some(self.index))
                .on_selection_changed(context.callback(move |index| select(Edit::Select(index)))),
        )]);
        let hint = self.error().unwrap_or_else(|| {
            if !status.is_empty() {
                review::visible_text(status)
            } else if let Some(error) = name_error {
                error
            } else if matches!(base, Base::New(..)) {
                "Use + to add tabs or Edit panes to split this tab. Creating a workspace won’t start sessions.".into()
            } else if self.layout.tabs.len() == 1 {
                "A workspace needs at least one tab.".into()
            } else if self.layout.tabs.iter().any(|tab| tab.pinned) {
                "Pinned tabs open first. Move tabs within their group or change their pin.".into()
            } else {
                "Changes apply on the next restore. Open sessions stay as they are.".into()
            }
        });
        ScrollViewer::new().content(
            StackPanel::new()
                .margin(24.0)
                .spacing(12.0)
                .max_width(610.0)
                .horizontal_alignment(HorizontalAlignment::Left)
                .children((
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                        .column_spacing(8.0)
                        .children((
                            TextBlock::new()
                                .font_size(24.0)
                                .text(heading)
                                .text_wrapping(TextWrapping::Wrap),
                            title_tools::button("Add tab from profile")
                                .grid_column(1)
                                .is_enabled(valid)
                                .on_click(click(Edit::Pick(profile::Target::Tab)))
                                .content(FontIcon::new().glyph("\u{e710}"))
                                .tooltip_with(title_tools::below("Add tab from profile")),
                            HyperlinkButton::new()
                                .grid_column(2)
                                .is_enabled(valid)
                                .on_click(click(Edit::OpenPanes))
                                .content("Edit panes…"),
                        )),
                    StackPanel::new().keyed_children(fields),
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(8.0)
                        .children((
                            picker,
                            StackPanel::new()
                                .grid_column(1)
                                .orientation(Orientation::Horizontal)
                                .children((
                                    icon(
                                        "Move tab earlier",
                                        "\u{e74a}",
                                        self.can_move_up(),
                                        Edit::Earlier,
                                    ),
                                    icon(
                                        "Move tab later",
                                        "\u{e74b}",
                                        self.can_move_down(),
                                        Edit::Later,
                                    ),
                                    icon(pin, glyph, valid, Edit::Pin),
                                    icon(
                                        "Remove tab from layout",
                                        "\u{e74d}",
                                        valid && self.layout.tabs.len() > 1,
                                        Edit::Remove,
                                    ),
                                )),
                        )),
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(8.0)
                        .children((
                            TextBlock::new()
                                .text(self.caption(original))
                                .vertical_alignment(VerticalAlignment::Center)
                                .text_wrapping(TextWrapping::Wrap),
                            Button::new()
                                .grid_column(1)
                                .is_enabled(valid && self.layout.active_tab != self.index)
                                .on_click(click(Edit::MakeActive))
                                .content("Select on open"),
                        )),
                    StackPanel::new().spacing(4.0).children((
                        TextBlock::new().text("Tab title"),
                        TextBox::new()
                            .automation_name("Saved tab title")
                            .text(&self.title)
                            .placeholder_text("Use the automatic title")
                            .on_text_changed(
                                context.callback(move |text| title(Edit::Title(text))),
                            ),
                    )),
                    TextBlock::new()
                        .text(hint)
                        .text_wrapping(TextWrapping::Wrap),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .style(ButtonStyle::Accent)
                                .is_enabled(valid && can_save)
                                .on_click(click(Edit::Save))
                                .content(save_label),
                            Button::new()
                                .on_click(click(Edit::Cancel))
                                .content("Cancel"),
                            icon("Reset tab changes", "\u{e7a7}", changed, Edit::Reset),
                        )),
                )),
        )
    }
}
