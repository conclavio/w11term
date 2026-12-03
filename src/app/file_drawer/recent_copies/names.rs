use super::*;

#[derive(Clone)]
pub enum Action {
    Show(PathBuf),
    Text(Arc<()>, String),
    Save(Arc<()>),
    Cancel(Arc<()>),
}

pub(super) struct State {
    ticket: Arc<()>,
    value: String,
}

impl State {
    fn changed(&self, saved: Option<&str>) -> bool {
        self.value.trim() != saved.unwrap_or_default()
    }

    pub(super) fn rows(
        &self,
        local: &Arc<()>,
        saved: Option<&str>,
        opening: bool,
        message: impl Fn(super::Action) -> Message + Copy + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> [KeyedView; 2] {
        let ticket = self.ticket.clone();
        let scope = local.clone();
        let button =
            |label: &str, action: Action, ready: bool| {
                let scope = local.clone();
                Button::new()
                    .is_enabled(ready && !opening)
                    .on_click(context.callback(move |_| {
                        message(super::Action::Name(scope.clone(), action.clone()))
                    }))
                    .content(label)
            };
        [
            KeyedView::new(
                "version-name",
                TextBox::new()
                    .automation_name("Version name")
                    .placeholder_text("Leave blank to clear the name")
                    .text(&self.value)
                    .is_enabled(!opening)
                    .on_text_changed(context.callback(move |text| {
                        message(super::Action::Name(
                            scope.clone(),
                            Action::Text(ticket.clone(), text),
                        ))
                    })),
            ),
            KeyedView::new(
                "version-name-actions",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button(
                            "Save name",
                            Action::Save(self.ticket.clone()),
                            self.changed(saved),
                        ),
                        button("Cancel naming", Action::Cancel(self.ticket.clone()), true),
                    )),
            ),
        ]
    }
}

pub(super) fn update(
    panel: &mut Panel,
    ticket: Arc<()>,
    action: Action,
    message: impl Fn(super::Action) -> Message + Copy + Send + 'static,
    context: &ComponentContext<TerminalApp>,
) {
    let Some(local) = panel
        .local
        .as_mut()
        .filter(|local| Arc::ptr_eq(&local.ticket, &ticket))
    else {
        return;
    };
    let Some(selected) = local
        .selected
        .as_mut()
        .filter(|selected| selected.edit.is_none() && selected.merge.is_none())
    else {
        return;
    };
    if let Action::Show(path) = action {
        if selected.path == path && selected.naming.is_none() {
            selected.naming = Some(State {
                ticket: Arc::new(()),
                value: selected.name.clone().unwrap_or_default(),
            });
            panel.status.clear();
        }
        return;
    }
    let Some(state) = &mut selected.naming else {
        return;
    };
    match action {
        Action::Text(identifier, text) if Arc::ptr_eq(&identifier, &state.ticket) => {
            state.value = text;
            panel.status.clear();
        }
        Action::Cancel(identifier) if Arc::ptr_eq(&identifier, &state.ticket) => {
            selected.naming = None;
            panel.status.clear();
        }
        Action::Save(identifier)
            if Arc::ptr_eq(&identifier, &state.ticket)
                && state.changed(selected.name.as_deref()) =>
        {
            let target = local.target.clone();
            let path = selected.path.clone();
            let value = state.value.clone();
            panel.opening = true;
            panel.status = "Saving the version name…".into();
            queue_local(message, ticket, context, move || {
                let named = target.name_copy(path, &value)?;
                Ok(LocalUpdate::Named {
                    path: named.path,
                    name: named.name,
                    label: named.label,
                })
            });
        }
        _ => {}
    }
}
