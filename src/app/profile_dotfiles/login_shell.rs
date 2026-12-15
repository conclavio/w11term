//! Ask for the login shell only when requested. A result is a suggestion,
//! never permission to prepare a bundle or change the remote account.
use super::*;
use tokio::sync::oneshot;

#[derive(Clone, Default)]
pub(super) enum Hint {
    #[default]
    Idle,
    Pending {
        ticket: Arc<()>,
        // Dropping the last draft cancels its bounded SSH request. The
        // background task holds the ticket, never the sender.
        _cancel: Arc<oneshot::Sender<()>>,
    },
    Found(DotfileShell),
    Unsupported,
    Unavailable,
}

impl Hint {
    pub(super) fn pending(&self) -> bool {
        matches!(self, Self::Pending { .. })
    }

    fn begin(&mut self) -> (Arc<()>, oneshot::Receiver<()>) {
        let (cancel, receiver) = oneshot::channel();
        let ticket = Arc::new(());
        *self = Self::Pending {
            ticket: ticket.clone(),
            _cancel: Arc::new(cancel),
        };
        (ticket, receiver)
    }

    fn finish(&mut self, ticket: &Arc<()>) -> bool {
        if !matches!(self, Self::Pending { ticket: current, .. } if Arc::ptr_eq(current, ticket)) {
            return false;
        }
        *self = Self::Idle;
        true
    }

    pub(super) fn view(
        &self,
        id: TabId,
        target: Option<ToolPane>,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let detail = match self {
            Self::Pending { .. } => "Checking the account default…".into(),
            _ if target.is_none() => String::new(),
            Self::Idle => "Optional. Check the account default over SSH.".into(),
            Self::Found(shell) => format!("Account default · {}", shell.label()),
            Self::Unsupported => "Unrecognized login shell. Choose your shell above.".into(),
            Self::Unavailable => "Could not check the login shell. Choose it above.".into(),
        };
        Grid::new()
            .columns([GridLength::Auto, GridLength::STAR])
            .column_spacing(8.0)
            .children((
                Button::new()
                    .is_enabled(enabled && target.is_some())
                    .on_click(ctx.callback(move |_| match target {
                        Some(target) => Message::ProfileDotfiles(id, Action::CheckShell(target)),
                        None => Message::ControlIdle,
                    }))
                    .content("Check login shell")
                    .tooltip_with(title_tools::below("Suggest the default shell using a separate SSH channel. No input goes to the terminal.")),
                TextBlock::new().grid_column(1)
                    .vertical_alignment(VerticalAlignment::Center)
                    .text_wrapping(TextWrapping::Wrap)
                    .text(detail),
            ))
    }
}

impl TerminalApp {
    pub(super) fn check_login_shell(
        &mut self,
        id: TabId,
        target: ToolPane,
        ctx: &ComponentContext<Self>,
    ) {
        if !self.can_review_starter(id, target) {
            return;
        }
        let remote = self
            .tab_for_pane(target.pane)
            .and_then(|id| self.tabs.get(id))
            .and_then(|tab| match &tab.page {
                Page::Terminal(live) => live.session.health_target(target.generation).ok(),
                _ => None,
            });
        let Some(Page::NewProfile(draft)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) else {
            return;
        };
        if !draft.dotfiles.can_prepare() {
            return;
        }
        let Some(remote) = remote else {
            draft.dotfiles.login_shell = Hint::Unavailable;
            return;
        };
        let (ticket, cancel) = draft.dotfiles.login_shell.begin();
        let reply = move |result| {
            Message::ProfileDotfiles(id, Action::ShellChecked(ticket.clone(), target, result))
        };
        let rejected = reply(Err(()));
        ctx.spawn_background_with_rejection(
            move |_| reply(remote.login_shell_blocking(cancel).map_err(|_| ())),
            rejected,
        );
    }

    pub(super) fn login_shell_checked(
        &mut self,
        id: TabId,
        target: ToolPane,
        ticket: &Arc<()>,
        result: Result<Option<DotfileShell>, ()>,
    ) {
        let Some(Page::NewProfile(draft)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) else {
            return;
        };
        if !draft.dotfiles.login_shell.finish(ticket)
            || !draft.dotfiles.can_prepare()
            || !self.can_review_starter(id, target)
        {
            return;
        }
        let Some(Page::NewProfile(draft)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) else {
            return;
        };
        draft.dotfiles.login_shell = match result {
            Ok(Some(shell)) => {
                draft.dotfiles.select_shell(shell);
                Hint::Found(shell)
            }
            Ok(None) => Hint::Unsupported,
            Err(()) => Hint::Unavailable,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_suggestion_cannot_replace_a_manual_choice_or_new_lookup() {
        let mut editor = Editor::default();
        let (old, mut cancelled) = editor.login_shell.begin();
        assert!(!editor.can_compose());
        editor.select_shell(DotfileShell::Fish);
        editor.select_shell(DotfileShell::Bash);
        assert!(matches!(
            cancelled.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        let (new, _receiver) = editor.login_shell.begin();
        assert!(!editor.login_shell.finish(&old));
        assert!(editor.login_shell.pending());
        assert!(editor.login_shell.finish(&new));
        assert!(!editor.login_shell.finish(&new));
        assert!(editor.can_compose());
        let (last, _receiver) = editor.login_shell.begin();
        editor.select_bundle("handmade.json".into());
        assert!(!editor.login_shell.finish(&last));
        assert_eq!(editor.bundle, "handmade.json");
    }
}
