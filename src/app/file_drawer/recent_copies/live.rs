use super::*;

pub struct Snapshot {
    pub(super) current: String,
    pub(super) difference: Difference,
}

pub(in crate::app::file_drawer) struct Request {
    ticket: Arc<()>,
    generation: u64,
    review: Arc<LocalReview>,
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
        if self.pending.is_some()
            || self.parsing
            || self.editor.is_some()
            || session.ssh_connection_at(self.generation).is_none()
        {
            panel.status =
                "The current SSH file is unavailable. Try refreshing the comparison.".into();
            return;
        }
        panel.opening = true;
        panel.status = "Reading the current SSH file…".into();
        let path = local.remote.clone();
        let request = Request {
            ticket,
            generation: self.generation,
            review,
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
                Ok(LocalUpdate::LiveCompared(Arc::new(Snapshot {
                    current,
                    difference,
                })))
            },
        );
    }
}
