use super::*;
use w11term::diagnostic_text::approval_text;

#[derive(Clone)]
pub enum Action {
    Review(PathBuf),
    Cancel(Arc<()>),
    Confirm(Arc<()>),
}

pub(super) fn rows(
    local: &Arc<()>,
    selected: &LocalSelection,
    confirmation: &Arc<()>,
    message: impl Fn(super::Action) -> Message + Copy + 'static,
    context: &ViewContext<TerminalApp>,
) -> [KeyedView; 3] {
    let button = |label: &str, action: Action| {
        let local = local.clone();
        Button::new()
            .on_click(context.callback(move |_| {
                message(super::Action::DeleteVersion(local.clone(), action.clone()))
            }))
            .content(label)
    };
    [
        KeyedView::new(
            "delete-version-identity",
            TextBlock::new()
                .text(format!(
                    "{}\n{}",
                    approval_text(&selected.label),
                    approval_text(&selected.path.to_string_lossy()),
                ))
                .text_wrapping(TextWrapping::Wrap),
        ),
        KeyedView::new(
            "delete-version-warning",
            TextBlock::new()
                .text("Permanently delete this Windows copy, its captured SSH original, and its saved deployment record?")
                .text_wrapping(TextWrapping::Wrap),
        ),
        KeyedView::new(
            "delete-version-actions",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    button("Keep archived version", Action::Cancel(confirmation.clone())),
                    button("Delete archived version", Action::Confirm(confirmation.clone())),
                )),
        ),
    ]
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
        .filter(|selected| selected.archived && !selected.is_editing() && selected.merge.is_none())
    else {
        return;
    };
    let matches_confirmation = |confirmation| {
        selected
            .delete_confirmation
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, confirmation))
    };
    match action {
        Action::Review(path)
            if path == selected.path
                && selected.show_actions
                && selected.delete_confirmation.is_none() =>
        {
            selected.delete_confirmation = Some(Arc::new(()));
            panel.status.clear();
        }
        Action::Cancel(confirmation) if matches_confirmation(&confirmation) => {
            selected.delete_confirmation = None;
        }
        Action::Confirm(confirmation) if matches_confirmation(&confirmation) => {
            selected.delete_confirmation = None;
            let target = local.target.clone();
            let path = selected.path.clone();
            panel.opening = true;
            panel.status = "Deleting the archived version…".into();
            queue_local(message, ticket, context, move || {
                target.delete_archived(&path)?;
                Ok(LocalUpdate::Deleted(path))
            });
        }
        _ => {}
    }
}
