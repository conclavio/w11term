use super::*;
use command_palette::{CommandId, ProfileDestination};
use std::path::Path;
use w11term::pane_layout::{Arrangement, Axis, Layout};

mod groups;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Selection {
    Profile(String),
    Group(String, Option<String>, Option<Arrangement>),
}

#[derive(Clone)]
pub(super) enum Target {
    First,
    Tab,
    Split(Arc<()>),
    Replace(Arc<()>),
}

impl Target {
    pub(super) fn valid(&self, panes: Option<&panes::Model>) -> bool {
        match (self, panes) {
            (Self::Tab, None) => true,
            (Self::Split(ticket) | Self::Replace(ticket), Some(model)) => {
                Arc::ptr_eq(ticket, &model.ticket) && model.error().is_none()
            }
            _ => false,
        }
    }
}

pub(super) struct Picker {
    target: Target,
    catalog: Profiles,
    counts: BTreeMap<String, usize>,
    filter: String,
    selected: Option<Selection>,
}

#[derive(Clone)]
pub(super) enum Event {
    Search(String),
    Choose(Selection),
    Arrange(Selection, Option<Arrangement>),
    Confirm(Option<Selection>, Option<Axis>),
    Cancel,
}

impl Draft {
    pub(super) fn update_picker(
        &mut self,
        event: Event,
        profiles: &Path,
    ) -> anyhow::Result<Outcome> {
        let Some(picker) = &mut self.picker else {
            return Ok(Outcome::Ignored);
        };
        match event {
            Event::Confirm(Some(choice), axis)
                if picker.selected.as_ref() == Some(&choice)
                    && picker.target.valid(self.panes.as_deref()) =>
            {
                match (&picker.target, axis, &mut self.panes, choice) {
                    (Target::Tab, None, None, Selection::Group(name, set, preset)) => {
                        picker.check_group(profiles, &name, set.as_deref(), preset)?;
                        let index = self.layout.add_ssh_group(
                            &picker.catalog,
                            &name,
                            set.as_deref(),
                            preset,
                        )?;
                        self.select(index);
                    }
                    (Target::Tab, None, None, Selection::Profile(name)) => {
                        let index = self
                            .layout
                            .add_profile_tab(picker.reviewed(profiles, &name)?)?;
                        self.select(index);
                    }
                    (Target::Replace(_), None, Some(model), Selection::Profile(name)) => {
                        model.replace_source(picker.reviewed(profiles, &name)?);
                        self.ticket = Arc::new(());
                    }
                    (Target::Split(_), Some(axis), Some(model), Selection::Profile(name)) => {
                        let source = picker.reviewed(profiles, &name)?;
                        let slot = model.current().slot;
                        let index = self.layout.split_profile_pane(
                            self.index,
                            &mut model.tab,
                            slot,
                            axis,
                            source,
                        )?;
                        model.select(index);
                        self.ticket = Arc::new(());
                    }
                    _ => return Ok(Outcome::Ignored),
                }
                self.picker = None;
            }
            Event::Cancel => {
                self.picker = None;
                self.ticket = Arc::new(());
            }
            other => return Ok(picker.edit(other)),
        }
        Ok(Outcome::Changed)
    }
}

impl Picker {
    pub(super) fn edit(&mut self, event: Event) -> Outcome {
        match event {
            Event::Search(filter) if self.filter != filter => {
                self.filter = filter;
                self.selected = None;
            }
            Event::Choose(choice) => {
                let visible = match &choice {
                    Selection::Group(name, set, _) => {
                        self.groups().contains(&(name.as_str(), set.as_deref()))
                    }
                    Selection::Profile(name) => self.matches().any(|item| item == *name),
                };
                if !visible {
                    return Outcome::Ignored;
                }
                self.selected = Some(choice);
            }
            Event::Arrange(choice, preset) if self.selected.as_ref() == Some(&choice) => {
                let Selection::Group(name, set, old) = choice else {
                    return Outcome::Ignored;
                };
                if old == preset || self.group_count(&name, set.as_deref()) < 2 {
                    return Outcome::Ignored;
                }
                self.selected = Some(Selection::Group(name, set, preset));
            }
            _ => return Outcome::Ignored,
        }
        Outcome::Changed
    }

    pub(super) fn first_layout(
        &self,
        profiles: &Path,
        choice: &Selection,
    ) -> anyhow::Result<Option<Workspace>> {
        if self.selected.as_ref() != Some(choice) || !matches!(self.target, Target::First) {
            return Ok(None);
        }
        match choice {
            Selection::Profile(name) => {
                let source = self.reviewed(profiles, name)?;
                Workspace::capture([(&Layout::Leaf(1), 1)], 0, |_| Ok(source.clone())).map(Some)
            }
            Selection::Group(name, set, preset) => {
                self.check_group(profiles, name, set.as_deref(), *preset)?;
                Workspace::from_ssh_group(&self.catalog, name, set.as_deref(), *preset).map(Some)
            }
        }
    }

    pub(super) fn load(
        target: Target,
        path: &Path,
        counts: BTreeMap<String, usize>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            target,
            catalog: ProfileStore::new(path.to_owned())?.catalog()?,
            counts,
            filter: String::new(),
            selected: None,
        })
    }

    pub(super) fn has_selection(&self) -> bool {
        self.selected.is_some()
    }

    // Share the profile palette's ranking and filters, never its launch action.
    fn matches(&self) -> impl Iterator<Item = String> {
        command_palette::profile_results(
            &self.catalog,
            ProfileDestination::Tab,
            &self.filter,
            None,
            self.counts.clone(),
        )
        .rows
        .into_iter()
        .filter_map(|row| match row.id {
            CommandId::LaunchProfile(_, name, _) => Some(name),
            _ => None,
        })
    }

    fn reviewed(&self, path: &Path, name: &str) -> anyhow::Result<SavedSource> {
        let current = ProfileStore::new(path.to_owned())?.catalog()?;
        let source = self.catalog.source(name).context("Profile unavailable")?;
        anyhow::ensure!(
            current.source(name).as_ref() == Some(&source),
            "The selected profile changed. Reopen the profile picker and review it again."
        );
        SavedSource::capture(&source, Some(name))
    }

    fn preview(&self) -> String {
        let Some(Selection::Profile(name)) = &self.selected else {
            return "Choose a profile to review it. Nothing will launch now.".into();
        };
        if let Some(ssh) = self.catalog.profiles.get(name) {
            return format!(
                "{}\nUses the SSH profile by name when you open this workspace.",
                review::visible_text(&review::address(ssh))
            );
        }
        self.catalog
            .source(name)
            .context("Profile unavailable")
            .and_then(|source| SavedSource::capture(&source, Some(name)))
            .map(|saved| {
                format!(
                    "{}\nSaves these local launch settings in the workspace.",
                    review::visible_text(&review::describe(&saved))
                )
            })
            .unwrap_or_else(|error| review::visible_text(&format!("{error:#}")))
    }

    fn replacement_summary(source: &SavedSource) -> String {
        let current = review::visible_text(&review::describe(source));
        let impact = match source {
            SavedSource::Startup { .. } => {
                "Replacing this pane removes the saved SSH startup settings. No command will transfer to the new profile."
            }
            SavedSource::Durable { .. } => {
                "Replacing this pane removes its reattach settings. The remote session keeps running."
            }
            SavedSource::Discovery(_) | SavedSource::HerdrDiscovery(_) => {
                "The new profile replaces the session browser in this pane."
            }
            SavedSource::Replay(_)
            | SavedSource::ViewRecording(_)
            | SavedSource::TimedReplay(_)
            | SavedSource::PausedReplay(_) => {
                "The recording stays on disk. This pane will open the new profile instead."
            }
            _ => "Only this pane will change. Its name, size and position stay the same.",
        };
        format!("Current · {current}\n{impact}")
    }

    pub(super) fn view(
        &self,
        id: TabId,
        ticket: Arc<()>,
        draft: Option<&Draft>,
        status: &str,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let dispatch = move |event| {
            Message::Workspace(WorkspaceAction::Manage(
                id,
                Action::EditTabs(Command(ticket.clone(), Edit::Profile(event))),
            ))
        };
        let click = |event: Event| {
            let send = dispatch.clone();
            context.callback(move |_| send(event.clone()))
        };
        let search = dispatch.clone();
        let group = match &self.selected {
            Some(Selection::Group(name, set, preset)) => Some((
                if preset.is_some() {
                    1
                } else {
                    self.group_count(name, set.as_deref())
                },
                self.group_preview(name, set.as_deref(), *preset, draft.map(|d| &d.layout)),
            )),
            _ => None,
        };
        let ready =
            self.has_selection() && group.as_ref().is_none_or(|(_, preview)| preview.is_ok());
        let confirm = |label: &str, axis: Option<Axis>| {
            Button::new()
                .style(if axis.is_none() {
                    ButtonStyle::Accent
                } else {
                    ButtonStyle::Default
                })
                .is_enabled(ready)
                .on_click(click(Event::Confirm(self.selected.clone(), axis)))
                .content(label)
        };
        let (heading, mut actions) = match self.target {
            Target::First => (
                "Start a workspace",
                vec![KeyedView::new("start", confirm("Start layout", None))],
            ),
            Target::Replace(_) => (
                "Replace pane from profile",
                vec![KeyedView::new("replace", confirm("Replace pane", None))],
            ),
            Target::Tab => (
                "Add tabs from profiles",
                vec![KeyedView::new(
                    "add",
                    confirm(
                        &match &group {
                            Some((count, _)) if *count > 1 => format!("Add {count} tabs"),
                            _ => "Add tab".to_owned(),
                        },
                        None,
                    ),
                )],
            ),
            Target::Split(_) => (
                "Split pane from profile",
                vec![
                    KeyedView::new("right", confirm("Split right", Some(Axis::Columns))),
                    KeyedView::new("below", confirm("Split below", Some(Axis::Rows))),
                ],
            ),
        };
        actions.push(KeyedView::new(
            "cancel",
            Button::new()
                .on_click(click(Event::Cancel))
                .content("Cancel"),
        ));
        let mut summary = Vec::new();
        if let Target::Replace(_) = self.target
            && let Some(pane) = draft
                .and_then(|d| d.panes.as_ref())
                .map(|model| model.current())
        {
            summary.push(KeyedView::new(
                "current",
                TextBlock::new()
                    .text(Self::replacement_summary(&pane.source))
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        let mut rows = self
            .matches()
            .map(|name| {
                let visible = review::visible_text(&name);
                let destination = self
                    .catalog
                    .profiles
                    .get(&name)
                    .map(|ssh| review::visible_text(&review::address(ssh)))
                    .unwrap_or_else(|| "Local".into());
                let choice = Selection::Profile(name.clone());
                let selected = self.selected.as_ref() == Some(&choice);
                KeyedView::new(
                    format!("profile-{name}"),
                    Button::new()
                        .automation_name(format!("Choose profile {visible}"))
                        .style(if selected {
                            ButtonStyle::Accent
                        } else {
                            ButtonStyle::Subtle
                        })
                        .on_click(click(Event::Choose(choice)))
                        .content(
                            TextBlock::new()
                                .text(format!("{visible} · {destination}"))
                                .text_wrapping(TextWrapping::Wrap),
                        ),
                )
            })
            .collect::<Vec<_>>();
        let groups = self.groups();
        if !groups.is_empty() {
            rows.push(KeyedView::new(
                "groups",
                TextBlock::new().text("SSH groups and recipient sets"),
            ));
            for (name, set) in groups {
                let chosen = matches!(&self.selected, Some(Selection::Group(group, subset, _))
                    if group == name && subset.as_deref() == set);
                let choice = Selection::Group(name.to_owned(), set.map(str::to_owned), None);
                let label = Self::group_label(name, set);
                let (kind, prefix) = if set.is_some() {
                    ("set", "Set")
                } else {
                    ("group", "Group")
                };
                let count = self.group_count(name, set);
                let noun = if count == 1 { "host" } else { "hosts" };
                rows.push(KeyedView::new(
                    format!("group-{name:?}-{set:?}"),
                    Button::new()
                        .automation_name(format!("Choose SSH {kind} {label}"))
                        .style(if chosen {
                            ButtonStyle::Accent
                        } else {
                            ButtonStyle::Subtle
                        })
                        .on_click(click(Event::Choose(choice)))
                        .content(format!("{prefix} · {label} · {count} {noun}")),
                ));
            }
        }
        if rows.is_empty() {
            rows.push(KeyedView::new(
                "empty",
                TextBlock::new().text("No matching profiles."),
            ));
        }
        ScrollViewer::new().content(
            StackPanel::new()
                .margin(24.0)
                .spacing(12.0)
                .max_width(610.0)
                .horizontal_alignment(HorizontalAlignment::Left)
                .children((
                    TextBlock::new().font_size(24.0).text(heading),
                    StackPanel::new().keyed_children(summary),
                    TextBox::new()
                        .automation_name("Find a profile")
                        .placeholder_text(if self.allows_groups() {
                            "Find a profile, group, set or host"
                        } else {
                            "Find a profile by name or host"
                        })
                        .text(&self.filter)
                        .on_text_changed(
                            context.callback(move |query| search(Event::Search(query))),
                        ),
                    ScrollViewer::new()
                        .max_height(260.0)
                        .content(StackPanel::new().spacing(2.0).keyed_children(rows)),
                    self.group_controls(click),
                    ScrollViewer::new().max_height(200.0).content(
                        TextBlock::new()
                            .text(if !status.is_empty() {
                                review::visible_text(status)
                            } else if let Some((_, preview)) = group {
                                preview.unwrap_or_else(|error| {
                                    review::visible_text(&error.to_string())
                                })
                            } else {
                                self.preview()
                            })
                            .text_wrapping(TextWrapping::Wrap),
                    ),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .keyed_children(actions),
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::pane_layout::Layout;

    #[test]
    fn replacement_is_bound_to_the_current_pane_and_reviewed_profile() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profiles.json");
        let profiles =
            r#"{"profiles":{"Shell":{"backend":"local","executable":"cmd.exe","args":["/q"]}}}"#;
        std::fs::write(&path, profiles).unwrap();
        let mut tree = Layout::Leaf(1);
        assert!(tree.split(1, 2, Axis::Rows));
        let layout = Workspace::capture([(&tree, 1)], 0, |_| Ok(SavedSource::Demo)).unwrap();
        let mut draft = Draft::new(&layout);
        let mut model = panes::Model::new(&layout.tabs[0]);
        let target = Target::Replace(model.ticket.clone());
        model.select(1);
        assert!(!target.valid(Some(&model)));
        let target = Target::Replace(model.ticket.clone());
        draft.panes = Some(Box::new(model));
        draft.picker = Some(Box::new(
            Picker::load(target, &path, BTreeMap::new()).unwrap(),
        ));
        let choose = || Event::Choose(Selection::Profile("Shell".into()));
        let confirm = || Event::Confirm(Some(Selection::Profile("Shell".into())), None);
        draft.update_picker(choose(), &path).unwrap();
        draft
            .update_picker(Event::Search("sh".into()), &path)
            .unwrap();
        assert!(matches!(
            draft.update_picker(confirm(), &path).unwrap(),
            Outcome::Ignored
        ));
        draft.update_picker(choose(), &path).unwrap();
        std::fs::write(&path, profiles.replace("/q", "/d")).unwrap();
        assert!(draft.update_picker(confirm(), &path).is_err());
        assert_eq!(draft.panes.as_ref().unwrap().tab, layout.tabs[0]);
        std::fs::write(&path, profiles).unwrap();
        draft.update_picker(confirm(), &path).unwrap();
        assert!(draft.picker.is_none());
        let model = draft.panes.unwrap();
        assert_eq!(model.tab.focused, 1);
        assert_eq!(model.current().slot, 2);
        assert!(
            matches!(&model.current().source, SavedSource::Local {shell, ..} if shell.args == ["/q"])
        );
        assert_eq!(draft.layout, layout);
    }
}
