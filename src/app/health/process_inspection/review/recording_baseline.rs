use super::*;
use w11term::ssh::health::process_memory::history::comparison::Comparison;

pub(super) const CHOOSE: &str = "Compare with saved process memory history…";

pub enum Action {
    Choose(Arc<()>),
    Selected(Arc<()>, Result<Option<Box<Selected>>, String>),
    Back(Arc<()>),
}

pub struct Selected {
    path: PathBuf,
    comparison: Comparison,
}

pub(super) struct Recording {
    pub(super) visit: Arc<()>,
    pub(super) review: history::Review,
}

#[derive(Clone, Default)]
pub(super) struct Picker {
    ticket: Option<Arc<()>>,
    error: Option<String>,
}

impl Picker {
    pub(super) fn idle(&self) -> bool {
        self.ticket.is_none()
    }

    pub(super) fn notice(&self) -> Option<&str> {
        if self.ticket.is_some() {
            Some("Opening baseline process memory history…")
        } else {
            self.error.as_deref()
        }
    }
}

pub(super) fn message(action: Action) -> Message {
    dispatch(super::Action::RecordingBaseline(action))
}

impl TerminalApp {
    pub(super) fn memory_recording_baseline_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Choose(visit) => self.choose_memory_recording_baseline(&visit, ctx),
            Action::Selected(ticket, result) => {
                self.memory_recording_baseline_selected(&ticket, result, ctx)
            }
            Action::Back(ticket) => {
                if let Some((visit, loaded)) = self.ready_memory_review()
                    && Arc::ptr_eq(visit, &ticket)
                    && let Loaded::HistoryPair(pair) = loaded
                    && let history_comparison::Source::Recording { return_to, .. } = &pair.source
                {
                    *visit = return_to.visit.clone();
                    let mut review = return_to.review.clone();
                    review.log_visit = Arc::new(());
                    *loaded = Loaded::History(review);
                }
            }
        }
    }

    fn ready_memory_review(&mut self) -> Option<(&mut Arc<()>, &mut Loaded)> {
        match &mut self.health.saved {
            Some(saved::ViewState::ProcessMemory(State::Ready { visit, loaded })) => {
                Some((visit, loaded.as_mut()))
            }
            _ => None,
        }
    }

    fn choose_memory_recording_baseline(&mut self, visit: &Arc<()>, ctx: &ComponentContext<Self>) {
        let Some(owner) = self
            .keyboard
            .hwnd()
            .filter(|_| self.export.pending.is_none())
        else {
            return;
        };
        let Some((active, loaded)) = self.ready_memory_review() else {
            return;
        };
        let Loaded::History(review) = loaded else {
            return;
        };
        if !Arc::ptr_eq(visit, active) || review.path.is_some() || !review.baseline.idle() {
            return;
        }

        let owner = owner.0 as usize;
        let recording = review.history.clone();
        let ticket = Arc::new(());
        review.baseline.ticket = Some(ticket.clone());
        review.baseline.error = None;
        let rejected = message(Action::Selected(
            ticket.clone(),
            Err("Process memory comparison worker is unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let load = || -> anyhow::Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let picked =
                        file_picker::pick(owner, file_picker::Purpose::OpenProcessMemoryBaseline)?;
                    let Some(selection) = picked.filter(|_| !scope.is_cancelled()) else {
                        return Ok(None);
                    };
                    let path = selection.path;
                    let comparison = Comparison::against_recording(&path, &recording)?;
                    Ok(Some(Box::new(Selected { path, comparison })))
                };
                message(Action::Selected(
                    ticket,
                    load().map_err(|error| format!("{error:#}")),
                ))
            },
            rejected,
        );
    }

    fn memory_recording_baseline_selected(
        &mut self,
        ticket: &Arc<()>,
        result: Result<Option<Box<Selected>>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some((visit, loaded)) = self.ready_memory_review() else {
            return;
        };
        let Loaded::History(review) = loaded else {
            return;
        };
        if !review
            .baseline
            .ticket
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(pending, ticket))
        {
            return;
        }
        review.baseline.ticket = None;
        match result {
            Ok(Some(selected)) => {
                let Selected { path, comparison } = *selected;
                let original = Recording {
                    visit: visit.clone(),
                    review: review.clone(),
                };
                let pair =
                    history_comparison::Pair::against_recording(path.clone(), comparison, original);
                *visit = Arc::new(());
                *loaded = Loaded::HistoryPair(Box::new(pair));
                self.remember_diagnostic(DiagnosticKind::HealthProcessMemoryHistory, [path], ctx);
            }
            Ok(None) => {}
            Err(error) => {
                review.baseline.error = Some(format!(
                    "Could not open the memory baseline · {}",
                    diagnostics::safe_text(&error)
                ));
            }
        }
    }
}
