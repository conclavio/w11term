use super::*;

pub struct Snapshot {
    pub(super) current: String,
    pub(super) difference: Difference,
    deployments: Result<recent::DeploymentMatch, String>,
    peer: BookmarkPeer,
}

impl Snapshot {
    pub(super) fn matched_version(&self) -> Option<&CopyEntry> {
        self.deployments.as_ref().ok()?.newest.as_ref()
    }

    pub(super) fn append_match(
        self: &Arc<Self>,
        rows: &mut Vec<KeyedView>,
        ticket: &Arc<()>,
        selected: &Path,
        opening: bool,
        message: impl Fn(Action) -> Message + Copy + 'static,
        context: &ViewContext<TerminalApp>,
    ) {
        let label = match &self.deployments {
            Ok(search) => match &search.newest {
                Some(entry) => {
                    let archive = if entry.archived { " · Archived" } else { "" };
                    format!("Matching deployment · {}{archive}", entry.label)
                }
                None if search.limited => {
                    "No matching deployment found in the scanned history.".into()
                }
                None => "No recorded deployment matches this SSH snapshot.".into(),
            },
            Err(error) => format!("Could not check the deployment history. {error}"),
        };
        rows.push(KeyedView::new(
            "deployment-match",
            TextBlock::new()
                .text(label)
                .text_wrapping(TextWrapping::Wrap),
        ));
        if self
            .matched_version()
            .is_some_and(|entry| entry.path != selected)
        {
            let action = Action::OpenMatchingDeployment(ticket.clone(), self.clone());
            rows.push(KeyedView::new(
                "open-matching-deployment",
                Button::new()
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .is_enabled(!opening)
                    .on_click(context.callback(move |_| message(action.clone())))
                    .content("Review matching deployment"),
            ));
        }
    }
}

pub(in crate::app::file_drawer) struct Request {
    ticket: Arc<()>,
    generation: u64,
    review: Arc<LocalReview>,
    target: Arc<LocalTarget>,
    peer: BookmarkPeer,
}

fn shown_snapshot<'a>(
    panel: &'a Panel,
    ticket: &Arc<()>,
    snapshot: &Arc<Snapshot>,
) -> Option<&'a LocalCopies> {
    let local = panel.local.as_ref()?;
    (!panel.opening
        && Arc::ptr_eq(&local.ticket, ticket)
        && local.selected.as_ref().is_some_and(|selected| {
            !selected.is_editing()
                && selected.merge.is_none()
                && matches!(
                    &selected.comparison,
                    Some(Comparison::Live(Some(current))) if Arc::ptr_eq(current, snapshot)
                )
        }))
    .then_some(local)
}

pub(super) fn open_matching(
    panel: &mut Panel,
    ticket: Arc<()>,
    snapshot: Arc<Snapshot>,
    message: impl Fn(Action) -> Message + Copy + Send + 'static,
    context: &ComponentContext<TerminalApp>,
) {
    let Some(local) = shown_snapshot(panel, &ticket, &snapshot) else {
        return;
    };
    let Some(entry) = snapshot.matched_version().filter(|entry| {
        local
            .selected
            .as_ref()
            .is_some_and(|selected| selected.path != entry.path)
    }) else {
        return;
    };
    let target = local.target.clone();
    let entry = entry.clone();
    panel.opening = true;
    panel.status = "Opening the matching deployment…".into();
    queue_local(message, ticket, context, move || {
        let catalog = target.catalog_with(entry.path.clone(), entry.archived)?;
        let review = target.review(&entry.path)?;
        ensure!(
            review.text == snapshot.current
                && catalog.copies.iter().any(|item| {
                    item.path == entry.path && item.deployed_at == entry.deployed_at
                }),
            "The recorded deployment changed. Refresh the SSH comparison."
        );
        Ok(LocalUpdate::DirectReview {
            catalog: Arc::new(catalog),
            path: entry.path,
            review: Ok(Arc::new(review)),
        })
    });
}

pub(super) fn save_snapshot(
    panel: &mut Panel,
    ticket: Arc<()>,
    snapshot: Arc<Snapshot>,
    message: impl Fn(Action) -> Message + Copy + Send + 'static,
    context: &ComponentContext<TerminalApp>,
) {
    let Some(path) = shown_snapshot(panel, &ticket, &snapshot).map(|local| local.remote.clone())
    else {
        return;
    };
    panel.opening = true;
    panel.status = "Saving the SSH snapshot…".into();
    queue_local(message, ticket, context, move || {
        let data = w11term::keys::data_dir()?;
        let (entry, catalog, review) =
            recent::save_ssh_snapshot(&data, &snapshot.peer, &path, snapshot.current.clone())?;
        Ok(LocalUpdate::NewVersion {
            entry: Arc::new(entry),
            catalog: Arc::new(catalog),
            review: Arc::new(review),
            saved: "Saved SSH snapshot",
        })
    });
}

impl FileDrawer {
    pub(super) fn compare_recent_live(
        &mut self,
        pane: u64,
        session: &Session,
        ticket: Arc<()>,
        copy: PathBuf,
        refresh: bool,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(panel) = self.recent_copies.as_mut().filter(|panel| !panel.opening) else {
            return;
        };
        let Some(local) = panel
            .local
            .as_mut()
            .filter(|local| Arc::ptr_eq(&local.ticket, &ticket))
        else {
            return;
        };
        let Some(selected) = local.selected.as_mut().filter(|selected| {
            selected.path == copy
                && selected.merge.is_none()
                && !selected.is_editing()
                && matches!(selected.comparison, Some(Comparison::Live(_))) == refresh
        }) else {
            return;
        };
        let Some(review) = selected.review.clone() else {
            return;
        };
        if !refresh {
            selected.comparison = Some(Comparison::Live(None));
        }
        let Some(connection) = session
            .ssh_connection_at(self.generation)
            .filter(|_| self.pending.is_none() && !self.parsing && self.editor.is_none())
        else {
            panel.status =
                "The current SSH file is unavailable. Try refreshing the comparison.".into();
            return;
        };
        panel.opening = true;
        panel.status = "Reading the current SSH file…".into();
        let path = local.remote.clone();
        let request = Request {
            ticket,
            generation: self.generation,
            review,
            target: local.target.clone(),
            peer: BookmarkPeer::from_connection(&connection),
        };
        if let Err(error) = self.job(
            pane,
            session,
            Operation::PreviewText { path },
            Step::CompareRecentCopy(request),
            context,
        ) && let Some(panel) = &mut self.recent_copies
        {
            panel.opening = false;
            panel.status = format!("{error:#}");
        }
    }

    pub(in crate::app::file_drawer) fn finish_recent_live_comparison(
        &mut self,
        pane: u64,
        request: Request,
        result: Result<Value, String>,
        context: &ComponentContext<TerminalApp>,
    ) {
        let Some(panel) = self
            .recent_copies
            .as_mut()
            .filter(|_| self.generation == request.generation)
        else {
            return;
        };
        let Some(Comparison::Live(previous)) = panel
            .local
            .as_ref()
            .filter(|local| Arc::ptr_eq(&local.ticket, &request.ticket))
            .and_then(|local| local.selected.as_ref())
            .and_then(|selected| selected.comparison.as_ref())
        else {
            return;
        };
        let current = match result.and_then(|reply| {
            reply["text"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| "SSH did not return the file as text.".into())
        }) {
            Ok(current) => current,
            Err(error) => {
                panel.opening = false;
                panel.status = if previous.is_some() {
                    format!(
                        "Could not refresh the SSH comparison. The previous comparison is still shown. {error}"
                    )
                } else {
                    format!("Could not compare with the current SSH file. {error}")
                };
                return;
            }
        };
        panel.status = "Comparing the saved version and the current SSH file…".into();
        queue_local(
            connected(pane, request.generation),
            request.ticket,
            context,
            move || {
                let difference = Difference::compare_files(&request.review.text, &current);
                let deployments = request
                    .target
                    .match_deployment(&current)
                    .map_err(|error| format!("{error:#}"));
                Ok(LocalUpdate::LiveCompared(Arc::new(Snapshot {
                    current,
                    difference,
                    deployments,
                    peer: request.peer,
                })))
            },
        );
    }
}
