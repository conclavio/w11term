use super::*;
use editor::conflict::{ChoiceAction, Choices, Labels};
use vscode::recent::LocalMerge;

#[derive(Clone)]
pub enum Action {
    Start,
    Choose(ChoiceAction),
    Review,
    BackToConflicts,
    Save,
    Cancel,
}

#[derive(Clone)]
pub enum Update {
    Planned(Arc<LocalMerge>, Option<Arc<LocalReview>>),
    Reviewed(Arc<LocalReview>),
    Saved {
        path: PathBuf,
        label: String,
        catalog: Arc<Catalog>,
    },
}

pub(super) struct State {
    merge: Arc<LocalMerge>,
    choices: Choices,
    preview: Option<Arc<LocalReview>>,
}

impl State {
    pub(super) fn rows(
        &self,
        ticket: &Arc<()>,
        opening: bool,
        message: impl Fn(super::Action) -> Message + Copy + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> [KeyedView; 2] {
        let button = |label: &str, enabled: bool, action: Action| {
            let ticket = ticket.clone();
            Button::new()
                .is_enabled(!opening && enabled)
                .on_click(context.callback(move |_| {
                    message(super::Action::Merge(ticket.clone(), action.clone()))
                }))
                .content(label)
        };
        let (content, next) = if let Some(preview) = &self.preview {
            let difference = preview
                .difference
                .as_ref()
                .expect("a merged review has a common original");
            let preview = if difference.changes.is_empty() {
                TextBlock::new()
                    .text("The merged text matches the original SSH file.")
                    .into()
            } else {
                vscode::difference_view(
                    difference,
                    "Merged working-copy differences",
                    TextWrapping::Wrap,
                )
            };
            (
                StackPanel::new().spacing(4.0).children((
                    TextBlock::new().text("Merged changes from the original SSH file"),
                    preview,
                )),
                button("Save merged copy", true, Action::Save),
            )
        } else {
            let ticket = ticket.clone();
            (
                self.choices.view(
                    !opening,
                    Labels::Saved,
                    move |action| {
                        let ticket = ticket.clone();
                        message(super::Action::Merge(ticket, Action::Choose(action)))
                    },
                    context,
                ),
                button("Review merged copy", self.choices.ready(), Action::Review),
            )
        };
        let revise = if self.preview.is_some() && !self.merge.plan.conflicts.is_empty() {
            button("Back to conflicts", true, Action::BackToConflicts)
        } else {
            View::empty()
        };
        [
            KeyedView::new("merge-content", content),
            KeyedView::new(
                "merge-actions",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        next,
                        revise,
                        button("Cancel local merge", true, Action::Cancel),
                    )),
            ),
        ]
    }
}

pub(super) fn start(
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
    let Some(selected) = &mut local.selected else {
        return;
    };
    type Work = Box<dyn FnOnce() -> Result<Update> + Send>;
    let (status, work): (&str, Work) = match action {
        Action::Start if selected.merge.is_none() => {
            let Some(comparison) = selected
                .comparison
                .as_ref()
                .filter(|pair| pair.difference.is_some())
            else {
                return;
            };
            let other = comparison.baseline.clone();
            let path = selected.path.clone();
            let target = local.target.clone();
            (
                "Preparing the local merge…",
                Box::new(move || {
                    let merge = target.plan_merge(&path, &other)?;
                    let preview = merge
                        .plan
                        .conflicts
                        .is_empty()
                        .then(|| merge.review(merge.plan.render(&[])?).map(Arc::new))
                        .transpose()?;
                    Ok(Update::Planned(Arc::new(merge), preview))
                }),
            )
        }
        Action::Choose(action) => {
            if let Some(state) = selected
                .merge
                .as_mut()
                .filter(|state| state.preview.is_none())
            {
                state.choices.select(action);
            }
            return;
        }
        Action::Review => {
            let Some(state) = selected
                .merge
                .as_ref()
                .filter(|state| state.preview.is_none() && state.choices.ready())
            else {
                return;
            };
            let merge = state.merge.clone();
            let choices = state.choices.clone();
            (
                "Reviewing merged changes…",
                Box::new(move || Ok(Update::Reviewed(Arc::new(merge.review(choices.render()?)?)))),
            )
        }
        Action::BackToConflicts => {
            if let Some(state) = selected
                .merge
                .as_mut()
                .filter(|state| !state.merge.plan.conflicts.is_empty())
            {
                state.preview = None;
                panel.status.clear();
            }
            return;
        }
        Action::Save => {
            let Some((state, preview)) = selected
                .merge
                .as_ref()
                .and_then(|state| Some((state, state.preview.as_ref()?)))
            else {
                return;
            };
            let merge = state.merge.clone();
            let preview = preview.clone();
            let target = local.target.clone();
            (
                "Saving a new local copy…",
                Box::new(move || {
                    let (entry, catalog) = target.save_merge(&merge, &preview)?;
                    Ok(Update::Saved {
                        path: entry.path,
                        label: entry.label,
                        catalog: Arc::new(catalog),
                    })
                }),
            )
        }
        Action::Cancel => {
            selected.merge = None;
            panel.status.clear();
            return;
        }
        _ => return,
    };
    panel.opening = true;
    panel.status = status.into();
    queue_local(message, ticket, context, move || {
        work().map(LocalUpdate::Merge)
    });
}

pub(super) fn finish(local: &mut LocalCopies, status: &mut String, update: Update) {
    let Some(selected) = &mut local.selected else {
        return;
    };
    status.clear();
    match update {
        Update::Planned(merge, preview) => {
            selected.merge = Some(State {
                choices: Choices::new(merge.plan.clone()),
                merge,
                preview,
            });
        }
        Update::Reviewed(preview) => {
            if let Some(state) = &mut selected.merge {
                state.preview = Some(preview);
            }
        }
        Update::Saved {
            path,
            label,
            catalog,
        } => {
            if let Some(preview) = selected.merge.take().and_then(|state| state.preview) {
                selected.review = Some(preview);
                selected.path = path;
                selected.label = label;
                selected.comparison = None;
                local.catalog = Some(catalog);
                *status = format!("Saved merged copy to {}", selected.path.display());
            }
        }
    }
}
