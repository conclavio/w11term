use super::*;

impl Browser {
    fn trace_snapshot(&self, source: flame_graph::Connection) -> Option<&Arc<Snapshot>> {
        let live = self.live.as_ref()?;
        if live.source.pane != source.pane
            || live.source.generation != source.generation
            || self.pending()
            || self.error.is_some()
            || self.watch.failed()
        {
            return None;
        }
        self.result.as_ref()
    }

    pub(super) fn trace_button(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        if !self.matches_live(&app.health) {
            return None;
        }
        let snapshot = self.trace_snapshot(app.profile_connection()?)?.clone();
        let visit = self.visit.clone();
        Some(process_tools::button(
            "Trace this process",
            "\u{e9d9}",
            true,
            ctx.callback(move |_| dispatch(Action::Trace(visit.clone(), snapshot.clone()))),
        ))
    }

    fn begin_trace(
        &mut self,
        source: flame_graph::Connection,
        visit: &Arc<()>,
        snapshot: &Arc<Snapshot>,
    ) -> Option<(NonZeroU32, u64)> {
        if !Arc::ptr_eq(&self.visit, visit) || !Arc::ptr_eq(self.trace_snapshot(source)?, snapshot)
        {
            return None;
        }
        // Keep the watch schedule and history for Back. Retire queued clicks
        // and the outstanding count read so the draft covers a stable sample.
        self.visit = Arc::new(());
        self.watch.cancel_pending();
        Some(self.identity)
    }
}

impl TerminalApp {
    pub(super) fn trace_handle_process(&mut self, visit: &Arc<()>, snapshot: &Arc<Snapshot>) {
        if self.picker.is_none()
            && self.switcher.is_none()
            && self.can_open_window_dialog()
            && let Some(source) = self.profile_connection()
            && let Some(browser) = &mut self.health.handles
            && let Some((pid, started)) = browser.begin_trace(source, visit, snapshot)
        {
            self.capture_health_process(source, pid, started, process_tools::Tool::Trace);
        }
    }
}

#[test]
fn trace_requires_the_live_visit_and_current_successful_snapshot() {
    let source = flame_graph::Connection {
        pane: 2,
        generation: 3,
    };
    let snapshot = Arc::new(Snapshot {
        observed_at: Local::now().fixed_offset(),
        handles: Arc::new(ProcessHandles {
            entries: vec![],
            boot_id: None,
            usage: None,
            limited: false,
            sockets_limited: false,
            capture_namespace: None,
        }),
        descriptor_history: None,
    });
    let visit = Arc::new(());
    let identity = (NonZeroU32::new(42).unwrap(), 7);
    let mut browser = Browser {
        visit: visit.clone(),
        live: None,
        identity,
        pending: None,
        result: Some(snapshot.clone()),
        baseline: Some(snapshot.clone()),
        changes_only: true,
        error: None,
        reveal: reveal::State::default(),
        watch: watch::State::default(),
        query: "log".into(),
        page: 1,
    };
    assert!(browser.begin_trace(source, &visit, &snapshot).is_none());
    browser.live = Some(LiveProcess {
        owner: Arc::new(()),
        source: Connection {
            pane: source.pane,
            generation: source.generation,
        },
    });
    let stale = flame_graph::Connection {
        generation: 4,
        ..source
    };
    assert!(browser.begin_trace(stale, &visit, &snapshot).is_none());
    let previous = Arc::new((*snapshot).clone());
    assert!(browser.begin_trace(source, &visit, &previous).is_none());
    browser.error = Some("PID changed".into());
    assert!(browser.begin_trace(source, &visit, &snapshot).is_none());
    browser.error = None;
    assert_eq!(
        browser.begin_trace(source, &visit, &snapshot),
        Some(identity)
    );
    assert!(browser.begin_trace(source, &visit, &snapshot).is_none());
    assert!(Arc::ptr_eq(browser.result.as_ref().unwrap(), &snapshot));
    assert!(Arc::ptr_eq(browser.baseline.as_ref().unwrap(), &snapshot));
    assert!(browser.changes_only && browser.query == "log" && browser.page == 1);
}
