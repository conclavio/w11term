use super::*;
use std::{cell::OnceCell, path::Path};

mod folder;
mod local;
mod ssh;
use local::LocalDraft;
use ssh::SshDraft;

#[derive(Clone)]
pub(super) enum Event {
    ChooseCommand,
    Saved(startup_commands::Action),
    Picked(Arc<()>, String, Result<Option<String>, String>),
    Directory(String),
    Command(String),
    Clear,
    Apply,
    Cancel,
}

enum Kind {
    Ssh(SshDraft),
    Local(LocalDraft),
}

pub(super) struct Form {
    kind: Kind,
    picking: Option<Arc<()>>,
    commands: Option<Box<startup_commands::OfflinePicker>>,
    // Keep both WinUI subscriptions alive when a change in the adjacent
    // field makes the form rerender before the next TextChanged arrives.
    directory_changed: OnceCell<Callback<String>>,
    command_changed: OnceCell<Callback<String>>,
}

impl Draft {
    pub(super) fn open_launch(
        &mut self,
        pane: &Arc<()>,
        profiles: &Path,
    ) -> anyhow::Result<Outcome> {
        let Some(model) = &mut self.panes else {
            return Ok(Outcome::Ignored);
        };
        if !Arc::ptr_eq(pane, &model.ticket) || model.error().is_some() {
            return Ok(Outcome::Ignored);
        }
        model.launch = Some(Box::new(Form {
            kind: match &model.current().source {
                source @ SavedSource::Local { .. } => Kind::Local(LocalDraft::load(source)?),
                source => Kind::Ssh(SshDraft::load(source, profiles)?),
            },
            picking: None,
            commands: None,
            directory_changed: OnceCell::new(),
            command_changed: OnceCell::new(),
        }));
        self.ticket = Arc::new(());
        Ok(Outcome::Changed)
    }

    pub(super) fn update_launch(
        &mut self,
        event: Event,
        profiles: &Path,
    ) -> anyhow::Result<Outcome> {
        let Some(model) = &mut self.panes else {
            return Ok(Outcome::Ignored);
        };
        let Some(form) = &mut model.launch else {
            return Ok(Outcome::Ignored);
        };
        if let Event::Picked(token, original, result) = event {
            return form.picked(&token, original, result);
        }
        if form.picking.is_some() {
            return Ok(Outcome::Ignored);
        }
        if let Some(picker) = &mut form.commands {
            let (Kind::Ssh(ssh), Event::Saved(action)) = (&mut form.kind, event) else {
                return Ok(Outcome::Ignored);
            };
            let mut fields = ssh.fields();
            if picker.update(action, &mut fields)? {
                ssh.command = fields.command;
                form.commands = None;
                // Remount both fields with fresh callbacks. A queued event from
                // the previous view cannot replace the command just selected.
                form.directory_changed.take();
                form.command_changed.take();
                self.ticket = Arc::new(());
            }
            return Ok(Outcome::Changed);
        }
        match event {
            Event::ChooseCommand => {
                let Kind::Ssh(ssh) = &form.kind else {
                    return Ok(Outcome::Ignored);
                };
                if !ssh.can_edit() {
                    return Ok(Outcome::Ignored);
                }
                form.commands = Some(Box::new(startup_commands::OfflinePicker::open(
                    ssh.fields(),
                )?));
                self.ticket = Arc::new(());
            }
            Event::Directory(value) => {
                let directory = match &mut form.kind {
                    Kind::Local(local) => &mut local.directory,
                    Kind::Ssh(ssh) => &mut ssh.directory,
                };
                if *directory == value {
                    return Ok(Outcome::Ignored);
                }
                *directory = value;
            }
            Event::Command(value) => {
                let Kind::Ssh(ssh) = &mut form.kind else {
                    return Ok(Outcome::Ignored);
                };
                let value = value.replace("\r\n", "\n").replace('\r', "\n");
                if value == ssh.command.replace("\r\n", "\n").replace('\r', "\n") {
                    return Ok(Outcome::Ignored);
                }
                ssh.command = value;
            }
            Event::Clear => match &mut form.kind {
                Kind::Ssh(ssh) => {
                    ssh.command.clear();
                    ssh.directory.clear();
                }
                Kind::Local(local) => local.directory.clear(),
            },
            Event::Apply if form.changed() => {
                let source = match &form.kind {
                    Kind::Ssh(ssh) => ssh.apply(profiles)?,
                    Kind::Local(local) => local.apply()?,
                };
                model.replace_source(source);
                model.launch = None;
                self.ticket = Arc::new(());
            }
            Event::Cancel => {
                model.launch = None;
                self.ticket = Arc::new(());
            }
            _ => return Ok(Outcome::Ignored),
        }
        Ok(Outcome::Changed)
    }
}

pub(super) fn source_row(
    id: TabId,
    draft: &Draft,
    model: &panes::Model,
    context: &ViewContext<TerminalApp>,
) -> View {
    let source = &model.current().source;
    let description = TextBlock::new()
        .text(review::visible_text(&review::describe(source)))
        .text_wrapping(TextWrapping::Wrap);
    if !matches!(
        source,
        SavedSource::SavedProfile(_)
            | SavedSource::Ssh(_)
            | SavedSource::Startup { .. }
            | SavedSource::Local { .. }
    ) {
        return description.into();
    }
    let launch = Command(draft.ticket.clone(), Edit::OpenLaunch(model.ticket.clone()));
    Grid::new()
        .columns([GridLength::STAR, GridLength::Auto])
        .column_spacing(8.0)
        .children((
            description.vertical_alignment(VerticalAlignment::Center),
            Button::new()
                .grid_column(1)
                .automation_name("Edit pane startup")
                .is_enabled(model.error().is_none())
                .on_click(context.callback(move |_| {
                    Message::Workspace(WorkspaceAction::Manage(
                        id,
                        Action::EditTabs(launch.clone()),
                    ))
                }))
                .content("Startup…"),
        ))
}

impl Form {
    pub(super) fn changed(&self) -> bool {
        match &self.kind {
            Kind::Ssh(ssh) => ssh.changed(),
            Kind::Local(local) => local.changed(),
        }
    }

    pub(super) fn view(
        &self,
        id: TabId,
        ticket: Arc<()>,
        status: &str,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let origin = ticket.clone();
        let send = move |event| {
            Message::Workspace(WorkspaceAction::Manage(
                id,
                Action::EditTabs(Command(ticket.clone(), Edit::Launch(event))),
            ))
        };
        let click = |event: Event| {
            let dispatch = send.clone();
            context.callback(move |_| dispatch(event.clone()))
        };
        let field = |change: fn(String) -> Event| {
            let dispatch = send.clone();
            context.callback(move |value| dispatch(change(value)))
        };
        let ssh = match &self.kind {
            Kind::Local(local) => return self.local_view(id, origin, local, status, context),
            Kind::Ssh(ssh) => ssh,
        };
        if let Some(picker) = &self.commands {
            return picker.view(&ssh.destination(), status, context, move |action| {
                send(Event::Saved(action))
            });
        }
        let error = ssh.error();
        let ok = error.is_none() && ssh.changed();
        let message = if !status.is_empty() {
            review::visible_text(status)
        } else if let Some(issue) = error {
            review::visible_text(&issue)
        } else if ssh.command.is_empty() && ssh.directory.is_empty() {
            "Use the SSH profile’s normal startup settings.".to_owned()
        } else {
            format!(
                "On open · {}",
                review::visible_text(&ssh.fields().description())
            )
        };
        ScrollViewer::new().content(
            StackPanel::new().spacing(12.0).margin(24.0).max_width(610.0)
                .horizontal_alignment(HorizontalAlignment::Left)
                .children((
                    TextBlock::new().font_size(24.0).text("SSH pane startup"),
                    TextBlock::new().text(review::visible_text(&ssh.destination())).text_wrapping(TextWrapping::Wrap),
                    TextBlock::new().text("The command runs when this workspace opens. The workspace file stores the text, so leave out passwords and tokens.").text_wrapping(TextWrapping::Wrap),
                    StackPanel::new().spacing(4.0).children((
                        TextBlock::new().text("Remote starting directory"),
                        TextBox::new().automation_name("Remote starting directory")
                            .is_enabled(ssh.can_edit())
                            .placeholder_text("/home/me/project")
                            .text(&ssh.directory)
                            .on_text_changed(self.directory_changed.get_or_init(|| field(Event::Directory)).clone()),
                    )),
                    StackPanel::new().spacing(4.0).children((
                        Grid::new().columns([GridLength::STAR, GridLength::Auto])
                            .children((
                                TextBlock::new().text("Remote startup command").vertical_alignment(VerticalAlignment::Center),
                                Button::new().grid_column(1)
                                    .automation_name("Choose saved startup command")
                                    .is_enabled(ssh.can_edit())
                                    .on_click(click(Event::ChooseCommand))
                                    .content("Choose saved…"),
                            )),
                        TextBox::new().automation_name("Remote startup command")
                            .is_enabled(ssh.can_edit())
                            .placeholder_text("Leave blank for an interactive shell")
                            .accepts_return(true)
                            .height(86.0)
                            .text(ssh.command.replace("\r\n", "\n").replace('\n', "\r"))
                            .on_text_changed(self.command_changed.get_or_init(|| field(Event::Command)).clone()),
                    )),
                    TextBlock::new().text(message).text_wrapping(TextWrapping::Wrap),
                    StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                        Button::new().style(ButtonStyle::Accent).is_enabled(ok)
                            .on_click(click(Event::Apply)).content("Apply startup"),
                        Button::new().on_click(click(Event::Cancel)).content("Cancel"),
                        Button::new().style(ButtonStyle::Subtle)
                            .is_enabled(!ssh.command.is_empty() || !ssh.directory.is_empty())
                            .on_click(click(Event::Clear)).content("Clear both"),
                    )),
                )),
        )
    }
}
