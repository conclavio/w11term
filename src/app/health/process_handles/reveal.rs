use super::*;
use crate::app::file_drawer::{LogStart, PreviewKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathAction {
    Show,
    Follow,
}

impl PathAction {
    fn failure(self, number: u32, reason: &str) -> String {
        let verb = match self {
            Self::Show => "show",
            Self::Follow => "follow",
        };
        format!("Could not {verb} FD {number} in SSH Files · {reason}")
    }

    fn destination(
        self,
        Connection { pane, generation }: Connection,
        HandleLocation { directory, name }: HandleLocation,
    ) -> Result<FileAction, String> {
        match self {
            Self::Show => Ok(FileAction::Reveal(pane, generation, directory, name)),
            Self::Follow => Ok(FileAction::RevealPreview(
                pane,
                generation,
                directory,
                name.ok_or("This descriptor is a directory. Use the folder icon to browse it.")?,
                PreviewKind::Log(LogStart::Follow),
            )),
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    pending: Option<Request>,
    error: Option<String>,
}

struct Request {
    number: u32,
    action: PathAction,
    pending: Pending,
}

impl State {
    pub(super) fn begin(
        &mut self,
        number: u32,
        action: PathAction,
    ) -> (Arc<()>, oneshot::Receiver<()>) {
        let ticket = Arc::new(());
        let (cancel, canceled) = oneshot::channel();
        self.error = None;
        self.pending = Some(Request {
            number,
            action,
            pending: Pending {
                ticket: ticket.clone(),
                _cancel: cancel,
            },
        });
        (ticket, canceled)
    }

    pub(super) fn finish(&mut self, ticket: &Arc<()>) -> Option<(u32, PathAction)> {
        self.pending
            .take_if(|request| Arc::ptr_eq(&request.pending.ticket, ticket))
            .map(|request| (request.number, request.action))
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

    pub(super) fn path_actions(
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
        let button = |action, label: String, glyph, tip| {
            let snapshot = snapshot.clone();
            title_tools::button(&label)
                .width(30.0)
                .height(28.0)
                .is_enabled(allowed && !self.pending())
                .on_click(ctx.callback(move |_| {
                    dispatch(Action::RevealPath(snapshot.clone(), number, action))
                }))
                .content(
                    FontIcon::new()
                        .glyph(glyph)
                        .tooltip_with(title_tools::below(tip)),
                )
        };
        let label = format!("Show FD {number} in SSH Files");
        let show = button(PathAction::Show, label.clone(), "\u{e8b7}", label);
        let follow = if handle.target == b"/" {
            View::empty()
        } else {
            button(
                PathAction::Follow,
                format!("Follow FD {number} in SSH Files"),
                "\u{e768}",
                format!("Follow FD {number} as a text log by path"),
            )
        };
        StackPanel::new()
            .grid_column(1)
            .orientation(Orientation::Horizontal)
            .children((follow, show))
    }
}

impl TerminalApp {
    pub(super) fn reveal_process_handle(
        &mut self,
        snapshot: Arc<Snapshot>,
        number: u32,
        action: PathAction,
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
                reveal.error = Some(action.failure(number, &format!("{error:#}")));
                return;
            }
        };
        let (ticket, canceled) = reveal.begin(number, action);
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
        let Some((number, action)) = browser.reveal.finish(ticket) else {
            return;
        };
        let Some(live) = &browser.live else { return };
        let source = live.source;
        let destination = match result.and_then(|location| action.destination(source, location)) {
            Ok(destination) => destination,
            Err(error) => {
                browser.reveal.error = Some(action.failure(number, &error));
                return;
            }
        };
        if self.can_reveal_health_path(source) {
            self.show_files_from_health(source, destination, ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_verified_file_can_start_a_log_on_the_original_connection() {
        let source = Connection {
            pane: 3,
            generation: 7,
        };
        let directory = || HandleLocation {
            directory: "/srv/work".into(),
            name: None,
        };
        assert!(PathAction::Follow.destination(source, directory()).is_err());
        assert!(matches!(PathAction::Show.destination(source, directory()),
            Ok(FileAction::Reveal(3, 7, dir, None)) if dir == "/srv/work"));
        let file = HandleLocation {
            name: Some("app log".into()),
            ..directory()
        };
        assert!(matches!(PathAction::Follow.destination(source, file),
            Ok(FileAction::RevealPreview(3, 7, dir, name, PreviewKind::Log(LogStart::Follow)))
                if dir == "/srv/work" && name == "app log"));
    }

    #[test]
    fn a_late_verification_cannot_follow_a_new_descriptor() {
        let mut state = State::default();
        let (retired, _cancel) = state.begin(7, PathAction::Follow);
        let (current, _cancel) = state.begin(8, PathAction::Show);
        assert_eq!(state.finish(&retired), None);
        assert_eq!(state.finish(&current), Some((8, PathAction::Show)));
        assert_eq!(state.finish(&current), None);
    }
}
