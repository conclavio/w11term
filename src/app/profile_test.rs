//! A single, cancellable SSH authentication attempt owned by its connection form.
use super::profile_dotfiles::account::{CheckedAccount, Home, Section};
use super::*;
use std::sync::{Mutex, mpsc::SyncSender};
use tokio::sync::{mpsc, oneshot};
use w11term::prompts::{Prompt, Prompts};
use w11term::ssh::{ConnectionProgress, ConnectionStep, Event, VerifiedSshRoute};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified {
    pub(super) route: Arc<VerifiedSshRoute>,
    pub(super) timings: String,
    // Only the account check explicitly requests SFTP. This follows the
    // verified login's lifetime and is never written to profile storage.
    pub(super) sftp_home: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    message: String,
    timings: Option<String>,
}

impl From<&str> for Failed {
    fn from(message: &str) -> Self {
        Self {
            message: message.into(),
            timings: None,
        }
    }
}

pub type Outcome = Result<Verified, Failed>;

fn timing_details(timings: &str) -> View {
    TextBlock::new()
        .text(timings)
        .is_text_selection_enabled(true)
        .text_wrapping(TextWrapping::Wrap)
        .into()
}

impl Verified {
    fn details(&self) -> View {
        StackPanel::new().spacing(8.0).children((
            timing_details(&self.timings),
            ssh_report::details(&self.route),
        ))
    }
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

fn failure(error: anyhow::Error, steps: &[Arc<ConnectionProgress>], finished: Instant) -> Failed {
    let Some(step) = steps.last() else {
        return Failed {
            message: format!("{error:#}"),
            timings: None,
        };
    };
    let (action, target) = inspector::ssh_step(step);
    let duration = elapsed(step.started_at, finished);
    // Keep the failed phase separate from any verified SSH identity. Only
    // timings and phase names are retained here, even for completed jumps.
    Failed {
        message: format!("{action} · {target} · {duration} in this step\n{error:#}"),
        timings: Some(format!("{} (failed)", setup_times(steps, finished))),
    }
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

#[derive(Clone, Default)]
pub(super) struct State {
    pub(super) running: Option<Box<Running>>,
    pub(super) result: Option<Outcome>,
    pub(super) expanded: bool,
}

impl State {
    pub(super) fn details_view(
        &self,
        id: TabId,
        context: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let (label, details) = match self.result.as_ref()? {
            Ok(verified) => ("Verified SSH route", verified.details()),
            Err(failed) => (
                "Failed SSH test timings",
                timing_details(failed.timings.as_deref()?),
            ),
        };
        Some(
            Expander::new()
                .automation_name(label)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_expanded(self.expanded)
                .on_is_expanded_changed(
                    context.callback(move |expanded| Message::TestDetailsExpanded(id, expanded)),
                )
                .slots([
                    SlotView::new(ExpanderSlot::Header, TextBlock::new().text(label)),
                    SlotView::new(ExpanderSlot::Content, details),
                ]),
        )
    }

    pub(super) fn tab_status(&self) -> &'static str {
        match (&self.running, &self.result) {
            (Some(test), _) if test.prompt.is_some() => "Draft · Input needed",
            (Some(_), _) => "Draft · Testing",
            (_, Some(Ok(_))) => "Draft · Test passed",
            (_, Some(Err(_))) => "Draft · Test failed",
            _ => "Draft",
        }
    }

    pub(super) fn feedback(&self, error: Option<&str>) -> Option<View> {
        let label = TextBlock::new()
            .text_wrapping(TextWrapping::Wrap)
            .is_text_selection_enabled(true);
        let test_error = self.result.as_ref().and_then(|test| test.as_ref().err());
        if let Some(error) = error.or(test_error.map(|failed| failed.message.as_str())) {
            return Some(
                ScrollViewer::new()
                    .max_height(96.0)
                    .content(label.text(error).foreground(Color::rgb(255, 160, 150))),
            );
        }
        let peer = &self.result.as_ref()?.as_ref().ok()?.route.destination;
        Some(
            label
                .text(format!(
                    "SSH login succeeded for {}@{} on port {}.",
                    peer.user, peer.host, peer.port
                ))
                .foreground(Color::rgb(130, 220, 160))
                .into(),
        )
    }

    pub(super) fn finish(&mut self, token: &Arc<()>, result: Outcome) -> bool {
        if !self
            .running
            .as_ref()
            .is_some_and(|test| Arc::ptr_eq(&test.token, token))
        {
            return false;
        }
        self.running = None;
        self.expanded = false;
        self.result = Some(result.map_err(|mut failed| {
            failed.message.insert_str(0, "Connection test failed. ");
            failed
        }));
        true
    }
}

impl Page {
    pub(super) fn connection_test(&self) -> Option<&State> {
        match self {
            Self::NewProfile(draft) if !draft.one_time_setup() => Some(&draft.test),
            Self::QuickConnect(draft) => Some(&draft.test),
            _ => None,
        }
    }

    pub(super) fn connection_test_mut(&mut self) -> Option<&mut State> {
        match self {
            Self::NewProfile(draft) if !draft.one_time_setup() => Some(&mut draft.test),
            Self::QuickConnect(draft) => Some(&mut draft.test),
            _ => None,
        }
    }

    pub(super) fn can_test_connection(&self) -> bool {
        match self {
            Self::NewProfile(draft) => !draft.one_time_setup() && draft.save_blocker().is_none(),
            Self::QuickConnect(draft) => draft.can_submit(),
            _ => false,
        }
    }
}

impl ProfileDraft {
    // These edits can resolve form errors but leave the SSH login unchanged.
    pub(super) fn presentation_changed(&mut self) {
        self.saved = false;
        self.error = None;
        self.reveal = None;
    }

    pub(super) fn clear_feedback(&mut self) {
        self.error = None;
        self.reveal = None;
        self.test = State::default();
    }
}

impl TerminalApp {
    pub(super) fn start_profile_test(&mut self, id: TabId, context: &ComponentContext<Self>) {
        self.run_profile_test(id, None, context);
    }

    pub(super) fn check_sync_account(
        &mut self,
        id: TabId,
        section: Section,
        home: Home,
        context: &ComponentContext<Self>,
    ) {
        let Some(Page::NewProfile(draft)) = self.tabs.get(id).map(|tab| &tab.page) else {
            return;
        };
        if self
            .dotfile_account(draft)
            .is_some_and(|account| account.connected())
        {
            return;
        }
        self.run_profile_test(id, Some((section, home)), context);
    }

    fn run_profile_test(
        &mut self,
        id: TabId,
        section: Option<(Section, Home)>,
        context: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(id)
            || self.identity_picker.is_some()
            || !self.can_open_window_dialog()
        {
            return;
        }
        let Some(tab) = self
            .tabs
            .get_mut(id)
            .filter(|tab| tab.page.can_test_connection())
        else {
            return;
        };
        let requested = if let Some((section, home)) = section {
            let Page::NewProfile(draft) = &mut tab.page else {
                return;
            };
            let Some(fingerprint) = section.begin_check(draft, &home) else {
                return;
            };
            Some((section, fingerprint, home))
        } else {
            None
        };
        let (state, options) = match &mut tab.page {
            Page::NewProfile(draft) => {
                draft.confirm_delete = false;
                draft.vault_forget.cancel_confirmation();
                draft.folder_revoke.cancel_confirmation();
                draft.clear_feedback();
                match draft.prepared_connection(self.store.path()) {
                    Ok(options) => (&mut draft.test, options),
                    Err(error) => {
                        draft.report_problem(id, error, context);
                        return;
                    }
                }
            }
            Page::QuickConnect(draft) => {
                draft.edited();
                match draft.prepare(self.store.path()) {
                    Ok((options, _)) => (&mut draft.test, options),
                    Err(error) => {
                        draft.error = Some(format!("{error:#}"));
                        return;
                    }
                }
            }
            _ => return,
        };
        let (test, mut cancelled) = Running::begin();
        let token = test.token.clone();
        let latest = test.latest.clone();
        let prompts = test.prompts.clone();
        state.running = Some(test);
        let wake = self.ui_wake.clone();
        let rejected = Message::TestFinished(
            id,
            token.clone(),
            Err("The window is busy. Try again.".into()),
            None,
        );
        context.spawn_background_with_rejection(move |_| {
            let mut steps = Vec::new();
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(anyhow::Error::from)
                .and_then(|runtime| runtime.block_on(async {
                    let (events, mut updates) = mpsc::channel(1);
                    let login = async {
                        if let Some((section, fingerprint, home)) = requested {
                            let (route, home) = match home {
                                Home::Lookup(()) => {
                                    let (route, home) = w11term::ssh::test_connection_home(options, prompts.clone(), Some(&events)).await?;
                                    (route, Home::Lookup(home.map_err(|e| format!("{e:#}"))))
                                }
                                Home::Manual(path) => {
                                    let route = w11term::ssh::test_connection_route(options, prompts.clone(), Some(&events)).await?;
                                    (route, Home::Manual(path))
                                }
                            };
                            Ok((route, Some(CheckedAccount { section, fingerprint, home })))
                        } else {
                            w11term::ssh::test_connection_route(options, prompts.clone(), Some(&events)).await.map(|route| (route, None))
                        }
                    };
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
            let (result, checked) = match result {
                Ok((Ok((route, checked)), finished)) => (Ok(Verified {
                    route,
                    timings: setup_times(&steps, finished),
                    sftp_home: None,
                }), checked),
                Ok((Err(error), finished)) => (Err(failure(error, &steps, finished)), None),
                Err(error) => (Err(Failed { message: format!("{error:#}"), timings: None }), None),
            };
            Message::TestFinished(id, token, result, checked)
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
            &steps[..3],
            start + Duration::from_millis(32),
        );
        assert_eq!(
            error.message,
            "Authenticating SSH user · Jump 1   ops@build.test:22 · 7 ms in this step\naccess denied"
        );
        assert_eq!(
            error.timings.as_deref(),
            Some(
                "SSH setup   32 ms (includes time spent answering prompts)\nJump 1   TCP 8 ms · Key exchange 17 ms · Authentication 7 ms (failed)"
            )
        );
    }

    #[test]
    fn errors_before_ssh_begins_have_no_timing_details() {
        let failed = failure(anyhow::anyhow!("invalid route"), &[], Instant::now());
        assert_eq!(failed.message, "invalid route");
        assert!(failed.timings.is_none());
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
            test: State {
                running: Some(test),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(draft.test.tab_status(), "Draft · Input needed");
    }

    #[test]
    fn editing_quick_connect_cancels_only_its_own_attempt_and_drops_late_results() {
        let (first, mut cancelled) = Running::begin();
        let stale = first.token.clone();
        let mut draft = quick_connect::Draft::default();
        draft.test.running = Some(first);
        assert_eq!(draft.test.tab_status(), "Draft · Testing");
        draft.edited();
        assert!(matches!(
            cancelled.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        let (second, _cancelled) = Running::begin();
        let current = second.token.clone();
        draft.test.running = Some(second);
        draft.test.finish(&stale, Err("old failure".into()));
        assert!(draft.test.running.is_some() && draft.test.result.is_none());
        draft.test.finish(&current, Err("new failure".into()));
        assert_eq!(draft.test.tab_status(), "Draft · Test failed");
        draft.edited();
        assert_eq!(draft.test.tab_status(), "Draft");
    }

    #[test]
    fn edits_cancel_pending_login_and_late_results_cannot_change_the_next_attempt() {
        let mut draft = ProfileDraft::default();
        let (first, mut cancelled) = Running::begin();
        let old_token = first.token.clone();
        draft.test.running = Some(first);
        assert!(draft.save_blocker().unwrap().contains("Testing SSH"));
        draft.clear_feedback();
        assert!(matches!(
            cancelled.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        let (second, _cancelled) = Running::begin();
        let token = second.token.clone();
        draft.test.running = Some(second);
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
            sftp_home: None,
            timings: "SSH setup".into(),
        };
        draft.test.finish(&old_token, Ok(route.clone()));
        assert!(draft.test.running.is_some() && draft.test.result.is_none());
        assert_eq!(draft.test.tab_status(), "Draft · Testing");
        draft.test.finish(&token, Err("unreachable".into()));
        assert!(draft.save_blocker().is_none());
        draft.error = Some("Enter a profile name".into());
        draft.presentation_changed();
        assert!(draft.error.is_none());
        draft.test.finish(&old_token, Ok(route.clone()));
        assert!(
            matches!(&draft.test.result, Some(Err(error)) if error.message.contains("unreachable"))
        );
        assert_eq!(draft.test.tab_status(), "Draft · Test failed");

        draft.clear_feedback();
        let (last, _cancelled) = Running::begin();
        let token = last.token.clone();
        draft.test.running = Some(last);
        draft.test.finish(&token, Ok(route.clone()));
        draft.test.expanded = true;
        draft.presentation_changed();
        assert_eq!(draft.test.result, Some(Ok(route)));
        assert_eq!(draft.test.tab_status(), "Draft · Test passed");
        assert!(draft.test.expanded);
        draft.clear_feedback();
        assert_eq!(draft.test.tab_status(), "Draft");
        assert!(draft.test.result.is_none());
        assert!(!draft.test.expanded);
    }
}
