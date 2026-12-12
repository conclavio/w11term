//! A single, cancellable SSH authentication attempt for an unsaved profile.
use super::*;
use std::sync::{Mutex, mpsc::SyncSender};
use tokio::sync::{mpsc, oneshot};
use w11term::prompts::{Prompt, Prompts};
use w11term::ssh::{ConnectionProgress, ConnectionStep, Event, VerifiedSshRoute};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified {
    pub(super) route: Arc<VerifiedSshRoute>,
    pub(super) timings: String,
}

fn elapsed(start: Instant, end: Instant) -> String {
    match end.saturating_duration_since(start).as_millis() {
        0 => "<1 ms".into(),
        ms => format!("{ms} ms"),
    }
}

fn setup_times(steps: &[Arc<ConnectionProgress>], finished: Instant) -> String {
    let Some(first) = steps.first() else {
        return String::new();
    };
    let mut summary = format!(
        "SSH setup   {} (includes time spent answering prompts)",
        elapsed(first.started_at, finished)
    );
    for (index, step) in steps.iter().enumerate() {
        let end = steps
            .get(index + 1)
            .map_or(finished, |next| next.started_at);
        if index == 0 || steps[index - 1].jump != step.jump {
            match step.jump {
                Some(i) => summary.push_str(&format!("\nJump {i}   ")),
                None => summary.push_str("\nDestination   "),
            }
        } else {
            summary.push_str(" · ");
        }
        let label = match step.step {
            ConnectionStep::OpeningTcp => "TCP",
            ConnectionStep::OpeningJumpChannel => "Tunnel",
            ConnectionStep::KeyExchange => "Key exchange",
            ConnectionStep::Authenticating => "Authentication",
            ConnectionStep::OpeningSessionChannel => "Session channel",
            ConnectionStep::RequestingTerminal => "PTY",
            ConnectionStep::PreparingRemoteProgram => "Remote program",
        };
        summary.push_str(&format!("{label} {}", elapsed(step.started_at, end)));
    }
    summary
}

fn failure(error: anyhow::Error, last: Option<&ConnectionProgress>, finished: Instant) -> String {
    let Some(step) = last else {
        return format!("{error:#}");
    };
    let (action, target) = inspector::ssh_step(step);
    let duration = elapsed(step.started_at, finished);
    format!("{action} · {target} · {duration} in this step\n{error:#}")
}

// One pending update per attempt. Fast jumps replace the previous step
// without filling the window's work queue ahead of an authentication prompt.
#[derive(Clone, Default)]
struct LatestStep(Arc<Mutex<Option<Arc<ConnectionProgress>>>>);

impl LatestStep {
    fn publish(&self, id: TabId, step: Arc<ConnectionProgress>, wake: &SyncSender<UiWork>) {
        let mut pending = self.0.lock().unwrap();
        if pending.is_none() && wake.try_send(UiWork::ProfileTestChanged(id)).is_err() {
            return;
        }
        *pending = Some(step);
    }
}

#[derive(Clone)]
pub(super) struct Running {
    token: Arc<()>,
    latest: LatestStep,
    // Only the editor owns the sender. Dropping the draft also stops the attempt.
    _cancel: Arc<oneshot::Sender<()>>,
    pub(super) prompts: Prompts,
    pub(super) prompt: Option<Prompt>,
    pub(super) login: Login,
    pub(super) status: String,
}

impl Running {
    fn begin() -> (Box<Self>, oneshot::Receiver<()>) {
        let (stop, cancelled) = oneshot::channel();
        let test = Self {
            token: Arc::new(()),
            latest: LatestStep::default(),
            _cancel: Arc::new(stop),
            prompts: Prompts::default(),
            prompt: None,
            login: Login::default(),
            status: "Testing SSH login… Editing the connection cancels this test.".into(),
        };
        (Box::new(test), cancelled)
    }

    pub(super) fn sync(&mut self) {
        if let Some(progress) = self.latest.0.lock().unwrap().take() {
            let (action, target) = inspector::ssh_step(&progress);
            self.status = format!("{action} · {target}\nEditing the connection cancels this test.");
        }
        let next = self.prompts.current();
        if next.as_ref().map(|p| p.id) != self.prompt.as_ref().map(|p| p.id) {
            self.login = Login::new(next.as_ref());
            self.prompt = next;
        }
    }
}

impl ProfileDraft {
    pub(super) fn tab_status(&self) -> &'static str {
        match (&self.testing, &self.tested) {
            (Some(test), _) if test.prompt.is_some() => "Draft · Input needed",
            (Some(_), _) => "Draft · Testing",
            (_, Some(Ok(_))) => "Draft · Test passed",
            (_, Some(Err(_))) => "Draft · Test failed",
            _ => "Draft",
        }
    }

    // These edits can resolve form errors but leave the SSH login unchanged.
    pub(super) fn presentation_changed(&mut self) {
        self.saved = false;
        self.error = None;
        self.reveal = None;
    }

    pub(super) fn clear_feedback(&mut self) {
        self.error = None;
        self.reveal = None;
        self.tested = None;
        self.expanded.remove(&profile_form::Section::TestRoute);
        self.testing = None;
    }

    pub(super) fn finish_test(&mut self, token: &Arc<()>, result: Result<Verified, String>) {
        if !self
            .testing
            .as_ref()
            .is_some_and(|test| Arc::ptr_eq(&test.token, token))
        {
            return;
        }
        self.testing = None;
        self.tested = Some(result.map_err(|error| format!("Connection test failed. {error}")));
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
                draft.report_problem(id, error, context);
                return;
            }
        };
        let (test, mut cancelled) = Running::begin();
        let token = test.token.clone();
        let latest = test.latest.clone();
        let prompts = test.prompts.clone();
        draft.testing = Some(test);
        let wake = self.ui_wake.clone();
        let rejected = Message::TestFinished(
            id,
            token.clone(),
            Err("The window is busy. Try again.".into()),
        );
        context.spawn_background_with_rejection(move |_| {
            let mut steps = Vec::new();
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(anyhow::Error::from)
                .and_then(|runtime| runtime.block_on(async {
                    let (events, mut updates) = mpsc::channel(1);
                    let login = w11term::ssh::test_connection_route(options, prompts.clone(), Some(&events));
                    tokio::pin!(login);
                    loop {
                        tokio::select! {
                            biased;
                            _ = &mut cancelled => anyhow::bail!("Connection test cancelled"),
                            result = &mut login => {
                                let finished = Instant::now();
                                // The login may publish its last step and finish in the same poll.
                                while let Ok(event) = updates.try_recv() {
                                    if let Event::ConnectionProgress(progress) = event {
                                        steps.push(progress);
                                    }
                                }
                                return Ok((result, finished));
                            }
                            _ = prompts.changed() => {
                                wake.try_send(UiWork::ProfileTestChanged(id))
                                    .map_err(|_| anyhow::anyhow!("The window is busy. Try again."))?;
                            }
                            Some(event) = updates.recv() => {
                                if let Event::ConnectionProgress(progress) = event {
                                    steps.push(progress.clone());
                                    latest.publish(id, progress, &wake);
                                }
                            }
                        }
                    }
                }));
            let result = match result {
                Ok((Ok(route), finished)) => Ok(Verified {
                    route,
                    timings: setup_times(&steps, finished),
                }),
                Ok((Err(error), finished)) => Err(failure(error, steps.last().map(AsRef::as_ref), finished)),
                Err(error) => Err(format!("{error:#}")),
            };
            Message::TestFinished(id, token, result)
        }, rejected);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_times_cover_each_hop_and_the_last_step_without_ui_updates() {
        use ConnectionStep::*;
        let start = Instant::now();
        let step = |jump, step, ms| {
            Arc::new(ConnectionProgress {
                started_at: start + Duration::from_millis(ms),
                step,
                user: "ops".into(),
                host: "build.test".into(),
                port: 22,
                jump,
            })
        };
        let steps = [
            step(Some(1), OpeningTcp, 0),
            step(Some(1), KeyExchange, 8),
            step(Some(1), Authenticating, 25),
            step(None, OpeningJumpChannel, 30),
            step(None, KeyExchange, 30),
            step(None, Authenticating, 44),
        ];
        assert_eq!(
            setup_times(&steps, start + Duration::from_millis(124)),
            "SSH setup   124 ms (includes time spent answering prompts)\n\
             Jump 1   TCP 8 ms · Key exchange 17 ms · Authentication 5 ms\n\
             Destination   Tunnel <1 ms · Key exchange 14 ms · Authentication 80 ms"
        );
        let error = failure(
            anyhow::anyhow!("access denied"),
            Some(&steps[2]),
            start + Duration::from_millis(32),
        );
        assert_eq!(
            error,
            "Authenticating SSH user · Jump 1   ops@build.test:22 · 7 ms in this step\naccess denied"
        );
        assert_eq!(
            failure(anyhow::anyhow!("invalid route"), None, start),
            "invalid route"
        );
    }

    #[test]
    fn progress_keeps_the_latest_step_and_only_wakes_its_own_attempt() {
        let (mut test, _cancelled) = Running::begin();
        let (wake, updates) = std::sync::mpsc::sync_channel(2);
        let mut step = ConnectionProgress {
            started_at: Instant::now(),
            step: ConnectionStep::OpeningJumpChannel,
            user: "ops".into(),
            host: "2001:db8::1".into(),
            port: 2222,
            jump: Some(2),
        };
        test.latest.publish(1, Arc::new(step.clone()), &wake);
        assert!(matches!(
            updates.try_recv(),
            Ok(UiWork::ProfileTestChanged(1))
        ));
        test.sync();
        assert!(test.status.contains("Opening tunnel"));
        assert!(test.status.contains("Jump 2   ops@[2001:db8::1]:2222"));
        for _ in 0..20 {
            test.latest.publish(1, Arc::new(step.clone()), &wake);
        }
        step.jump = None;
        step.step = ConnectionStep::Authenticating;
        step.host = "app\nexample".into();
        test.latest.publish(1, Arc::new(step), &wake);
        assert!(matches!(
            updates.try_recv(),
            Ok(UiWork::ProfileTestChanged(1))
        ));
        assert!(updates.try_recv().is_err());
        let (mut next, _cancelled) = Running::begin();
        next.sync();
        assert!(next.status.starts_with("Testing SSH login"));
        test.sync();
        assert!(test.status.contains("Authenticating SSH user"));
        assert!(test.status.contains("Destination   ops@app�example:2222"));
        assert!(!test.status.contains("Jump 2"));
    }

    #[test]
    fn tab_status_never_includes_authentication_details() {
        let (mut test, _cancelled) = Running::begin();
        test.prompt = Some(Prompt {
            id: 1,
            question: w11term::prompts::Question::IdentityPassphrase {
                identity: "private key path".into(),
                retry: false,
            },
        });
        let draft = ProfileDraft {
            testing: Some(test),
            ..Default::default()
        };
        assert_eq!(draft.tab_status(), "Draft · Input needed");
    }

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
        let route = Arc::new(VerifiedSshRoute {
            destination: w11term::ssh::VerifiedSshPeer {
                host: "build.test".into(),
                port: 2222,
                user: "ops".into(),
                key_fingerprint: "SHA256:verified".into(),
                authentication: w11term::ssh::VerifiedSshAuthentication::None,
                host_key_alias: None,
                initial_algorithms: None,
            },
            jump_hosts: vec![],
        });
        let route = Verified {
            route,
            timings: "SSH setup".into(),
        };
        draft.finish_test(&old_token, Ok(route.clone()));
        assert!(draft.testing.is_some() && draft.tested.is_none());
        assert_eq!(draft.tab_status(), "Draft · Testing");
        draft.finish_test(&token, Err("unreachable".into()));
        assert!(draft.save_blocker().is_none());
        draft.error = Some("Enter a profile name".into());
        draft.presentation_changed();
        assert!(draft.error.is_none());
        draft.finish_test(&old_token, Ok(route.clone()));
        assert!(matches!(&draft.tested, Some(Err(error)) if error.contains("unreachable")));
        assert_eq!(draft.tab_status(), "Draft · Test failed");

        draft.clear_feedback();
        let (last, _cancelled) = Running::begin();
        let token = last.token.clone();
        draft.testing = Some(last);
        draft.finish_test(&token, Ok(route.clone()));
        draft.expanded.insert(profile_form::Section::TestRoute);
        draft.presentation_changed();
        assert_eq!(draft.tested, Some(Ok(route)));
        assert_eq!(draft.tab_status(), "Draft · Test passed");
        assert!(draft.expanded.contains(&profile_form::Section::TestRoute));
        draft.clear_feedback();
        assert_eq!(draft.tab_status(), "Draft");
        assert!(draft.tested.is_none());
        assert!(!draft.expanded.contains(&profile_form::Section::TestRoute));
    }
}
