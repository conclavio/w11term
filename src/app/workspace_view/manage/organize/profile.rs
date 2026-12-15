use super::*;
use command_palette::{CommandId, ProfileDestination};
use std::path::Path;
use w11term::pane_layout::Axis;

#[derive(Clone)]
pub(super) enum Target {
    Tab,
    Split(Arc<()>),
}

impl Target {
    pub(super) fn valid(&self, panes: Option<&panes::Model>) -> bool {
        match (self, panes) {
            (Self::Tab, None) => true,
            (Self::Split(ticket), Some(model)) => {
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
    selected: Option<String>,
}

#[derive(Clone)]
pub(super) enum Event {
    Search(String),
    Choose(String),
    Confirm(String, Option<Axis>),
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
            Event::Search(filter) if picker.filter != filter => {
                picker.filter = filter;
                picker.selected = None;
            }
            Event::Choose(name) if picker.matches().any(|item| item == name) => {
                picker.selected = Some(name);
            }
            Event::Confirm(name, axis)
                if picker.selected.as_ref() == Some(&name)
                    && picker.target.valid(self.panes.as_deref()) =>
            {
                let source = picker.reviewed(profiles, &name)?;
                match (&picker.target, axis, &mut self.panes) {
                    (Target::Tab, None, None) => {
                        let index = self.layout.add_profile_tab(source)?;
                        self.select(index);
                    }
                    (Target::Split(_), Some(axis), Some(model)) => {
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
            _ => return Ok(Outcome::Ignored),
        }
        Ok(Outcome::Changed)
    }
}

impl Picker {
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
        let Some(name) = &self.selected else {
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

    pub(super) fn view(
        &self,
        id: TabId,
        ticket: Arc<()>,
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
        let confirm = |label: &str, axis: Option<Axis>| {
            Button::new()
                .style(if axis.is_none() {
                    ButtonStyle::Accent
                } else {
                    ButtonStyle::Default
                })
                .is_enabled(self.has_selection())
                .on_click(click(Event::Confirm(
                    self.selected.clone().unwrap_or_default(),
                    axis,
                )))
                .content(label)
        };
        let (heading, mut actions) = match self.target {
            Target::Tab => (
                "Add tab from profile",
                vec![KeyedView::new("add", confirm("Add tab", None))],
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
                let selected = self.selected.as_ref() == Some(&name);
                KeyedView::new(
                    format!("profile-{name}"),
                    Button::new()
                        .automation_name(format!("Choose profile {visible}"))
                        .style(if selected {
                            ButtonStyle::Accent
                        } else {
                            ButtonStyle::Subtle
                        })
                        .on_click(click(Event::Choose(name)))
                        .content(
                            TextBlock::new()
                                .text(format!("{visible} · {destination}"))
                                .text_wrapping(TextWrapping::Wrap),
                        ),
                )
            })
            .collect::<Vec<_>>();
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
                    TextBox::new()
                        .automation_name("Find a profile")
                        .placeholder_text("Find a profile by name or host")
                        .text(&self.filter)
                        .on_text_changed(
                            context.callback(move |query| search(Event::Search(query))),
                        ),
                    ScrollViewer::new()
                        .max_height(260.0)
                        .content(StackPanel::new().spacing(2.0).keyed_children(rows)),
                    TextBlock::new()
                        .text(if status.is_empty() {
                            self.preview()
                        } else {
                            review::visible_text(status)
                        })
                        .text_wrapping(TextWrapping::Wrap),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .keyed_children(actions),
                )),
        )
    }
}
