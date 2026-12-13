use super::*;
use text_draft::{DraftInput, InputAction, TextDraft};
use vscode::recent::EditSource;

#[derive(Clone)]
pub enum Action {
    Start,
    Input(Arc<()>, InputAction),
    Tool(Arc<()>, Tool),
}

#[derive(Clone, Copy)]
pub enum Tool {
    Save,
    Back,
    Keep,
    Discard,
}

#[derive(Clone, Copy)]
enum Leave {
    Review,
    Close,
}

pub(super) struct State {
    ticket: Arc<()>,
    source: Arc<EditSource>,
    draft: TextDraft,
    input: DraftInput,
    confirm: Option<Leave>,
}

impl State {
    pub(super) fn new(source: Arc<EditSource>) -> Self {
        Self {
            ticket: Arc::new(()),
            draft: TextDraft::new(&source.text),
            source,
            input: DraftInput::default(),
            confirm: None,
        }
    }

    pub(super) fn work_finished(&mut self) {
        self.input.invalidate();
    }

    fn dirty(&self) -> bool {
        self.draft.contents() != self.source.text
    }

    fn can_save(&self) -> bool {
        self.input.ready() && (self.source.requires_text_copy || self.dirty())
    }

    fn confirm(&mut self, intent: Option<Leave>) {
        self.confirm = intent;
        self.input.reset();
        // The next TextBox gets its own callbacks after the original has left.
        self.ticket = Arc::new(());
    }

    pub(super) fn rows(
        &self,
        ticket: &Arc<()>,
        opening: bool,
        message: impl Fn(super::Action) -> Message + Copy + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> [KeyedView; 2] {
        let button = |label: &str, available: bool, tool| {
            let ticket = ticket.clone();
            let edit = self.ticket.clone();
            Button::new()
                .is_enabled(available && !opening)
                .on_click(context.callback(move |_| {
                    message(super::Action::Edit(
                        ticket.clone(),
                        Action::Tool(edit.clone(), tool),
                    ))
                }))
                .content(label)
        };
        let (content, first, second) = if self.confirm.is_some() {
            (
                TextBlock::new()
                    .text("Discard the changes to this draft?")
                    .into(),
                button("Keep editing", true, Tool::Keep),
                button("Discard local edits", true, Tool::Discard),
            )
        } else {
            let ticket = ticket.clone();
            let edit = self.ticket.clone();
            (
                self.input.view(
                    &self.draft,
                    ("Local copy text", "sftp-local-copy-text"),
                    !opening,
                    move |action| {
                        message(super::Action::Edit(
                            ticket.clone(),
                            Action::Input(edit.clone(), action),
                        ))
                    },
                    context,
                ),
                button(
                    if self.source.requires_text_copy {
                        "Save as text copy"
                    } else {
                        "Save as new copy"
                    },
                    self.can_save(),
                    Tool::Save,
                ),
                button("Back to review", true, Tool::Back),
            )
        };
        [
            KeyedView::new(
                "edit-actions",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((first, second)),
            ),
            KeyedView::new(
                if self.confirm.is_some() {
                    "confirm-edit-discard"
                } else {
                    "edit-input"
                },
                content,
            ),
        ]
    }
}

pub(super) fn reopen_after_close(panel: &mut Panel) -> bool {
    if panel.opening {
        return false;
    }
    let Some(state) = panel
        .local
        .as_mut()
        .and_then(|local| local.selected.as_mut())
        .and_then(|selected| selected.edit.as_mut())
        .filter(|state| state.dirty())
    else {
        return false;
    };
    let intent = if state.confirm.is_some() {
        None
    } else {
        Some(Leave::Close)
    };
    state.confirm(intent);
    panel.status.clear();
    true
}

pub(super) fn start(
    panel: &mut Panel,
    ticket: Arc<()>,
    action: Action,
    message: impl Fn(super::Action) -> Message + Copy + Send + 'static,
    context: &ComponentContext<TerminalApp>,
) -> bool {
    let Some(local) = panel
        .local
        .as_mut()
        .filter(|local| Arc::ptr_eq(&local.ticket, &ticket))
    else {
        return false;
    };
    let Some(selected) = local
        .selected
        .as_mut()
        .filter(|selected| selected.merge.is_none() && selected.naming.is_none())
    else {
        return false;
    };
    match action {
        Action::Start if selected.edit.is_none() && selected.review.is_some() => {
            let target = local.target.clone();
            let path = selected.path.clone();
            panel.opening = true;
            panel.status = "Opening the working copy…".into();
            queue_local(message, ticket, context, move || {
                let source = target.edit_source(&path)?;
                Ok(LocalUpdate::Editing(Arc::new(source)))
            });
        }
        Action::Input(edit, action) => {
            let Some(state) = selected
                .edit
                .as_mut()
                .filter(|state| Arc::ptr_eq(&state.ticket, &edit) && state.confirm.is_none())
            else {
                return false;
            };
            match action {
                InputAction::Mounted => state.input.mounted(),
                InputAction::Text(text) if state.input.ready() => {
                    state.input.edit(&mut state.draft, text);
                    panel.status.clear();
                }
                InputAction::Text(_) => {}
            }
        }
        Action::Tool(edit, tool) => {
            let Some(state) = selected
                .edit
                .as_mut()
                .filter(|state| Arc::ptr_eq(&state.ticket, &edit))
            else {
                return false;
            };
            match tool {
                Tool::Back if state.confirm.is_none() => {
                    if state.dirty() {
                        state.confirm(Some(Leave::Review));
                    } else {
                        selected.edit = None;
                    }
                    panel.status.clear();
                }
                Tool::Keep if state.confirm.is_some() => state.confirm(None),
                Tool::Discard if state.confirm.is_some() => {
                    let close = matches!(state.confirm, Some(Leave::Close));
                    selected.edit = None;
                    panel.status.clear();
                    return close;
                }
                Tool::Save if state.confirm.is_none() && state.can_save() => {
                    let target = local.target.clone();
                    let source = state.source.clone();
                    let text = state.draft.contents();
                    state.input.invalidate();
                    panel.opening = true;
                    panel.status = "Saving a new local copy…".into();
                    queue_local(message, ticket, context, move || {
                        let (entry, catalog, review) = target.save_edit(&source, text)?;
                        Ok(LocalUpdate::NewVersion {
                            entry: Arc::new(entry),
                            catalog: Arc::new(catalog),
                            review: Arc::new(review),
                            saved: "Saved edited copy",
                        })
                    });
                }
                _ => {}
            }
        }
        _ => {}
    }
    false
}
