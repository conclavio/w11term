//! Reveal a verified executable without downloading it or opening a preview.
use super::*;

pub(super) struct Check {
    owner: Arc<()>,
    source: Connection,
    ticket: Arc<()>,
    pending: Option<oneshot::Sender<()>>,
    error: Option<String>,
}

impl Check {
    pub(super) fn current(&self, app: &TerminalApp) -> bool {
        app.health.trace_draft.is_none()
            && app.health.process_inspection_source() == Some(self.source)
            && app.inspected_process(&self.owner).is_some()
    }
}

pub(super) fn field(
    app: &TerminalApp,
    owner: &Arc<()>,
    path: &str,
    can_browse: bool,
    ctx: &ViewContext<TerminalApp>,
) -> KeyedView {
    let check = app
        .health
        .executable
        .as_ref()
        .filter(|check| Arc::ptr_eq(&check.owner, owner));
    let waiting = check.is_some_and(|check| check.pending.is_some());
    let status = if waiting {
        View::from(caption("Checking the executable…"))
    } else if let Some(error) = check.and_then(|check| check.error.as_deref()) {
        View::from(caption(error))
    } else {
        View::empty()
    };
    let visit = owner.clone();
    let expected = path.to_owned();
    KeyedView::new(
        "Executable",
        StackPanel::new().spacing(1.).children((
            app.health
                .process_grid(owner, process_tools::Row::Executable, ctx)
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(4.)
                .children((
                    StackPanel::new().spacing(1.).children((
                        caption("Executable"),
                        TextBlock::new()
                            .text(path)
                            .is_text_selection_enabled(true)
                            .text_wrapping(TextWrapping::Wrap),
                    )),
                    Border::new().grid_column(1).content(process_tools::button(
                        "Show executable in Files",
                        "\u{e8b7}",
                        can_browse && !waiting,
                        ctx.callback(move |_| {
                            Message::Health(Action::ShowExecutable(visit.clone(), expected.clone()))
                        }),
                    )),
                )),
            status,
        )),
    )
}

impl TerminalApp {
    pub(super) fn check_executable(
        &mut self,
        owner: Arc<()>,
        path: String,
        ctx: &ComponentContext<Self>,
    ) {
        let Some((_, pid, started)) = self.inspected_process(&owner) else {
            return;
        };
        let Some(source) = self.health.process_inspection_source() else {
            return;
        };
        if !self.can_reveal_health_path(source)
            || self.health.trace_draft.is_some()
            || self
                .health
                .executable
                .as_ref()
                .is_some_and(|job| job.pending.is_some())
        {
            return;
        }
        let Some(session) = self
            .health_log_session()
            .filter(|s| s.pane_id == source.pane)
        else {
            return;
        };
        let target = session.health_target(source.generation);
        let (cancel, canceled) = oneshot::channel();
        let ticket = Arc::new(());
        self.health.executable = Some(Check {
            owner,
            source,
            ticket: ticket.clone(),
            pending: Some(cancel),
            error: None,
        });
        let rejected = Message::Health(Action::ExecutableChecked(
            ticket.clone(),
            Err("Executable lookup worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = target
                    .and_then(|target| {
                        target.process_executable_blocking(pid, started, &path, canceled)
                    })
                    .map_err(|error| format!("{error:#}"));
                Message::Health(Action::ExecutableChecked(ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn executable_checked(
        &mut self,
        ticket: Arc<()>,
        result: Result<(String, String), String>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(check) = self
            .health
            .executable
            .as_ref()
            .filter(|check| Arc::ptr_eq(&check.ticket, &ticket) && check.pending.is_some())
        else {
            return;
        };
        let source = check.source;
        if !check.current(self) || !self.can_reveal_health_path(source) {
            self.health.executable = None;
            return;
        }
        match result {
            Ok((directory, name)) => {
                let owner = check.owner.clone();
                self.health.executable = None;
                self.show_process_files(
                    source,
                    &owner,
                    process_tools::Row::Executable,
                    FileAction::Reveal(source.pane, source.generation, directory, Some(name)),
                    ctx,
                );
            }
            Err(error) => {
                let check = self.health.executable.as_mut().unwrap();
                check.pending = None;
                check.error = Some(format!("Could not show executable · {error}"));
            }
        }
    }
}
