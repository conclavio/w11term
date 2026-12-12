//! A single, cancellable SSH authentication attempt for an unsaved profile.
use super::*;
use tokio::sync::oneshot;
use w11term::prompts::{Prompt, Prompts};

#[derive(Clone)]
pub(super) struct Running {
    token: Arc<()>,
    // Only the editor owns the sender. Dropping the draft also stops the attempt.
    _cancel: Arc<oneshot::Sender<()>>,
    pub(super) prompts: Prompts,
    pub(super) prompt: Option<Prompt>,
    pub(super) login: Login,
}

impl Running {
    fn begin() -> (Box<Self>, oneshot::Receiver<()>) {
        let (stop, cancelled) = oneshot::channel();
        let test = Self {
            token: Arc::new(()),
            _cancel: Arc::new(stop),
            prompts: Prompts::default(),
            prompt: None,
            login: Login::default(),
        };
        (Box::new(test), cancelled)
    }

    pub(super) fn sync_prompt(&mut self) {
        let next = self.prompts.current();
        if next.as_ref().map(|p| p.id) != self.prompt.as_ref().map(|p| p.id) {
            self.login = Login::new(next.as_ref());
            self.prompt = next;
        }
    }
}

impl ProfileDraft {
    pub(super) fn clear_feedback(&mut self) {
        self.error = None;
        self.tested = None;
        self.testing = None;
    }

    pub(super) fn finish_test(&mut self, token: &Arc<()>, result: Result<(), String>) {
        if !self
            .testing
            .as_ref()
            .is_some_and(|test| Arc::ptr_eq(&test.token, token))
        {
            return;
        }
        self.testing = None;
        match result {
            Ok(()) => {
                self.tested = Some(format!(
                    "SSH login succeeded for {}@{} on port {}.",
                    self.user.trim(),
                    self.host.trim(),
                    self.port.trim()
                ))
            }
            Err(error) => self.error = Some(format!("Connection test failed. {error}")),
        }
    }
}

impl TerminalApp {
    pub(super) fn start_profile_test(&mut self, id: TabId, context: &ComponentContext<Self>) {
        let Some(Page::NewProfile(draft)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) else {
            return;
        };
        if draft.save_blocker().is_some() {
            return;
        }
        draft.confirm_delete = false;
        draft.vault_forget.cancel_confirmation();
        draft.folder_revoke.cancel_confirmation();
        draft.clear_feedback();
        let prepared = draft.prepared_connection(self.store.path());
        let options = match prepared {
            Ok(options) => options,
            Err(error) => {
                draft.error = Some(format!("{error:#}"));
                return;
            }
        };
        let (test, mut cancelled) = Running::begin();
        let token = test.token.clone();
        let prompts = test.prompts.clone();
        draft.testing = Some(test);
        let wake = self.profile_wake.clone();
        let rejected = Message::TestFinished(
            id,
            token.clone(),
            Err("The window is busy. Try again.".into()),
        );
        context.spawn_background_with_rejection(move |_| {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(anyhow::Error::from)
                .and_then(|runtime| runtime.block_on(async {
                    let login = w11term::ssh::test_connection(options, prompts.clone());
                    tokio::pin!(login);
                    loop {
                        tokio::select! {
                            biased;
                            _ = &mut cancelled => return Ok(()),
                            result = &mut login => return result,
                            _ = prompts.changed() => {
                                wake.try_send(UiWork::ProfilePrompt(id))
                                    .map_err(|_| anyhow::anyhow!("The window is busy. Try again."))?;
                            }
                        }
                    }
                }));
            Message::TestFinished(id, token, result.map_err(|error| format!("{error:#}")))
        }, rejected);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_cancel_pending_login_and_late_results_cannot_change_the_next_attempt() {
        let mut draft = ProfileDraft::default();
        let (first, mut cancelled) = Running::begin();
        let old_token = first.token.clone();
        draft.testing = Some(first);
        assert!(draft.save_blocker().unwrap().contains("Testing SSH"));
        draft.clear_feedback();
        assert!(matches!(
            cancelled.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        let (second, _cancelled) = Running::begin();
        let token = second.token.clone();
        draft.testing = Some(second);
        draft.finish_test(&old_token, Ok(()));
        assert!(draft.testing.is_some() && draft.tested.is_none());
        draft.finish_test(&token, Err("unreachable".into()));
        assert!(draft.save_blocker().is_none());
        assert!(draft.error.as_deref().unwrap().contains("unreachable"));
        draft.finish_test(&old_token, Ok(()));
        assert!(draft.tested.is_none());
    }
}
