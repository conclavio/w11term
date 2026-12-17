use super::*;

#[derive(Default)]
pub(super) struct State {
    pending: Option<Request>,
    error: Option<String>,
}

struct Request {
    number: u32,
    pending: Pending,
}

impl State {
    pub(super) fn begin(&mut self, number: u32) -> (Arc<()>, oneshot::Receiver<()>) {
        let ticket = Arc::new(());
        let (cancel, canceled) = oneshot::channel();
        self.error = None;
        self.pending = Some(Request {
            number,
            pending: Pending {
                ticket: ticket.clone(),
                _cancel: cancel,
            },
        });
        (ticket, canceled)
    }

    pub(super) fn finish(&mut self, ticket: &Arc<()>) -> Option<u32> {
        self.pending
            .take_if(|request| Arc::ptr_eq(&request.pending.ticket, ticket))
            .map(|request| request.number)
    }

    pub(super) fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn status(&self) -> Option<String> {
        self.pending
            .as_ref()
            .map(|request| format!("Checking FD {}…", request.number))
            .or_else(|| {
                self.error
                    .as_ref()
                    .map(|error| diagnostics::safe_text(error))
            })
    }
}

impl Browser {
    pub(in crate::app::health) fn can_reveal_path(&self, app: &TerminalApp) -> bool {
        self.live
            .as_ref()
            .is_some_and(|live| app.can_reveal_health_path(live.source))
    }

    pub(super) fn reveal_button(
        &self,
        handle: Option<&ProcessHandle>,
        snapshot: &Arc<Snapshot>,
        allowed: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some(handle) =
            handle.filter(|handle| self.live.is_some() && handle.files_path().is_some())
        else {
            return View::empty();
        };
        let number = handle.number;
        let label = format!("Show FD {number} in SSH Files");
        let snapshot = snapshot.clone();
        title_tools::button(&label)
            .grid_column(1)
            .width(30.0)
            .height(28.0)
            .is_enabled(allowed && !self.pending())
            .on_click(ctx.callback(move |_| dispatch(Action::RevealPath(snapshot.clone(), number))))
            .content(
                FontIcon::new()
                    .glyph("\u{e8b7}")
                    .tooltip_with(title_tools::below(label)),
            )
    }
}

impl TerminalApp {
    pub(super) fn reveal_process_handle(
        &mut self,
        snapshot: Arc<Snapshot>,
        number: u32,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(browser) = self.health.handles.as_ref().filter(|browser| {
            !browser.pending()
                && browser
                    .result
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &snapshot))
        }) else {
            return;
        };
        let Some(live) = &browser.live else { return };
        let source = live.source;
        if !self.can_reveal_health_path(source) {
            return;
        }
        let Some(index) = snapshot
            .handles
            .entries
            .iter()
            .position(|handle| handle.number == number && handle.files_path().is_some())
        else {
            return;
        };
        let identity = browser.identity;
        let target = self
            .health_log_session()
            .filter(|session| session.pane_id == source.pane)
            .context("The selected SSH pane changed")
            .and_then(|session| session.health_target(source.generation));
        let reveal = &mut self.health.handles.as_mut().unwrap().reveal;
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                reveal.error = Some(format!(
                    "Could not show FD {number} in SSH Files · {error:#}"
                ));
                return;
            }
        };
        let (ticket, canceled) = reveal.begin(number);
        let rejected = dispatch(Action::PathRead(
            ticket.clone(),
            Err("Process handle path worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = target
                    .process_handle_location_blocking(
                        identity,
                        &snapshot.handles.entries[index],
                        snapshot.handles.boot_id.as_deref(),
                        canceled,
                    )
                    .map_err(|error| format!("{error:#}"));
                dispatch(Action::PathRead(ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn process_handle_path_read(
        &mut self,
        ticket: &Arc<()>,
        result: Result<HandleLocation, String>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(browser) = &mut self.health.handles else {
            return;
        };
        let Some(number) = browser.reveal.finish(ticket) else {
            return;
        };
        let Some(live) = &browser.live else { return };
        let source = live.source;
        let location = match result {
            Ok(location) => location,
            Err(error) => {
                browser.reveal.error =
                    Some(format!("Could not show FD {number} in SSH Files · {error}"));
                return;
            }
        };
        if self.can_reveal_health_path(source) {
            self.show_files_from_health(
                source,
                FileAction::Reveal(
                    source.pane,
                    source.generation,
                    location.directory,
                    location.name,
                ),
                ctx,
            );
        }
    }
}
