//! Back from a diagnostic opened by SSH Health should restore the inspection,
//! not start a new Health session or move another pane to the previous host.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Capture {
    Cpu,
    Packets,
    Trace(TabId),
    Forward(TabId),
    Scratchpad(TabId),
    Inspection(TabId),
    Triage,
}

impl Panel {
    fn suspend_for_capture(&mut self, tool: Capture) {
        if !self.open || self.connection.is_none() || self.saved.is_some() {
            return;
        }
        self.open = false;
        self.resize.close();
        self.timer = None;
        // Cancel a sample in flight. Its ticket must not update a resumed page.
        self.pending = None;
        self.capture_return = Some(tool);
    }

    fn can_resume(&self, tool: Capture, active: Option<flame_graph::Connection>) -> bool {
        !self.open
            && self.capture_return == Some(tool)
            && self.connection.is_some_and(|source| {
                active.is_some_and(|current| {
                    current.pane == source.pane && current.generation == source.generation
                })
            })
    }
}

impl TerminalApp {
    pub(super) fn health_triage_source(&self) -> Option<flame_graph::Connection> {
        let Connection { pane, generation } = self.health.connection?;
        (self.health.section() == Some(Section::Overview)
            && self.health.baseline_picker.is_none()
            && self.triage.can_review_from_health())
        .then_some(flame_graph::Connection { pane, generation })
    }

    pub(super) fn review_health_triage(&mut self, source: flame_graph::Connection) {
        if self.picker.is_some()
            || self.switcher.is_some()
            || !self.can_open_window_dialog()
            || self.health_triage_source() != Some(source)
            || self.profile_connection() != Some(source)
        {
            return;
        }
        let Some(Ok(target)) = self.triage_session().map(Session::triage_target) else {
            return;
        };
        if target.connection_generation() != source.generation {
            return;
        }
        self.preserve_health_for_capture(Capture::Triage);
        self.command_reference.close();
        self.triage.preview_from_health(source.pane, target);
        self.set_diagnostics_drawer(Some(diagnostics::Drawer::Triage));
    }

    pub(in crate::app) fn preserve_health_for_capture(&mut self, tool: Capture) {
        self.health.suspend_for_capture(tool);
    }

    fn live_health_tab(&self, tool: Capture) -> bool {
        let Some(source) = self.health.connection else {
            return false;
        };
        match tool {
            Capture::Trace(tab) => self.live_trace_return(tab, source.pane, source.generation),
            Capture::Forward(tab) => self.live_forward_return(tab, source.pane, source.generation),
            Capture::Scratchpad(tab) => {
                self.live_scratchpad_return(tab, source.pane, source.generation)
            }
            Capture::Inspection(tab) => {
                self.live_inspection_return(tab, source.pane, source.generation)
            }
            _ => false,
        }
    }

    pub(in crate::app) fn health_forward_active(&self, id: TabId) -> bool {
        self.active_health_capture() == Some(Capture::Forward(id))
    }

    pub(super) fn active_health_capture(&self) -> Option<Capture> {
        let tool = self.health.capture_return?;
        let open = match tool {
            Capture::Cpu => self.flame_graph.open,
            Capture::Packets => self.packet_capture.open,
            Capture::Triage => self.triage.open,
            Capture::Trace(tab)
            | Capture::Forward(tab)
            | Capture::Scratchpad(tab)
            | Capture::Inspection(tab) => {
                return (!self.health.open
                    && !self.command_reference.open
                    && !self.diagnostics_open
                    && !self.triage.open
                    && !self.packet_capture.open
                    && !self.flame_graph.open
                    && self.tabs.active_id() == Some(tab)
                    && self.live_health_tab(tool))
                .then_some(tool);
            }
        };
        (open && self.health.can_resume(tool, self.profile_connection())).then_some(tool)
    }

    pub(in crate::app) fn health_capture_back(&self) -> Option<Message> {
        self.active_health_capture()
            .map(|_| Message::Health(Action::ReturnFromCapture))
    }

    // Clicking an existing scratchpad tab (or reopening it from the palette)
    // bypasses the inspection buttons. Suspend before normal transport
    // reconciliation sees a non-terminal tab and drops the detail page.
    pub(super) fn reconcile_scratchpad_visit(&mut self, ctx: &ComponentContext<Self>) {
        if let Some(tool @ (Capture::Scratchpad(_) | Capture::Inspection(_))) =
            self.health.capture_return
        {
            // Choosing the original terminal tab is also a return. Do not
            // change the user's selection or cover another open drawer.
            if self.health.can_resume(tool, self.profile_connection())
                && self.active_drawer().is_none()
            {
                self.health.capture_return = None;
                self.show_live_health(ctx);
            }
        } else if self.health.open
            && let Some(tab) = self.tabs.active_id()
            && self.active_drawer() == Some(ActiveDrawer::Health)
            && self.health.can_review_inspection()
            && self.health.scratchpad_inspection().is_some()
            && let Some(tool) = [Capture::Scratchpad(tab), Capture::Inspection(tab)]
                .into_iter()
                .find(|tool| self.live_health_tab(*tool))
        {
            self.preserve_health_for_capture(tool);
        }
    }

    pub(in crate::app) fn scratchpad_subject(
        &self,
        tab: TabId,
        source: (u64, u64),
    ) -> Option<CheckSubject> {
        if self.active_health_capture() != Some(Capture::Scratchpad(tab))
            || self.health.connection
                != Some(Connection {
                    pane: source.0,
                    generation: source.1,
                })
        {
            return None;
        }
        self.health.scratchpad_inspection()
    }

    pub(super) fn release_stale_capture(&mut self) {
        let Some(tool) = self.health.capture_return else {
            return;
        };
        // Switching panes during a diagnostic leaves Health paused. Back still
        // resumes it only on the original live shell (active_health_capture).
        let review = match tool {
            Capture::Triage => self.triage.health_return_source(),
            Capture::Cpu => self.flame_graph.health_review_source(),
            Capture::Packets => self.packet_capture.health_review_source(),
            Capture::Trace(_)
            | Capture::Forward(_)
            | Capture::Scratchpad(_)
            | Capture::Inspection(_) => {
                if !self.health.open && self.live_health_tab(tool) {
                    return;
                }
                None
            }
        };
        if let Some(review) = review
            && self.health.can_resume(tool, Some(review))
            && self
                .history_log_session(review.pane, review.generation)
                .is_some()
        {
            return;
        }
        // A tool launched by the live report owns the next Back. Keep
        // Health suspended only while that tool can still return to it.
        if tool == Capture::Triage
            && self
                .triage_drawer_return()
                .or_else(|| self.triage_trace_return().map(|(_, source)| source))
                .is_some_and(|source| self.health.can_resume(tool, Some(source)))
        {
            return;
        }
        if self.active_health_capture().is_none() {
            self.close_health();
        }
    }

    pub(super) fn resume_after_capture(&mut self, ctx: &ComponentContext<Self>) {
        let Some(tool) = self.active_health_capture() else {
            return;
        };
        if matches!(
            tool,
            Capture::Trace(_)
                | Capture::Forward(_)
                | Capture::Scratchpad(_)
                | Capture::Inspection(_)
        ) {
            let Some(tab) = self
                .health
                .connection
                .and_then(|source| self.tab_for_pane(source.pane))
            else {
                return;
            };
            if !self.tabs.select(tab) {
                return;
            }
            self.sync_selection(ctx);
            self.activate(ctx);
        }
        self.health.capture_return = None;
        self.set_diagnostics_drawer(None);
        self.show_live_health(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_health_keeps_history_but_only_resumes_on_the_same_session() {
        let source = Connection {
            pane: 7,
            generation: 2,
        };
        let active = flame_graph::Connection {
            pane: 7,
            generation: 2,
        };
        let (cancel, mut canceled) = oneshot::channel();
        let mut panel = Panel {
            open: true,
            connection: Some(source),
            pending: Some(Pending {
                source,
                ticket: Arc::new(()),
                _cancel: cancel,
                processes: ProcessScope::None,
                slot_at: Instant::now(),
                started_at: chrono::Local::now().fixed_offset(),
            }),
            ..Default::default()
        };
        panel.expanded[Resource::Network as usize] = true;
        panel.suspend_for_capture(Capture::Packets);
        assert!(!panel.open);
        assert!(matches!(
            canceled.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        assert!(panel.expanded[Resource::Network as usize]);
        assert!(panel.can_resume(Capture::Packets, Some(active)));
        assert!(!panel.can_resume(Capture::Cpu, Some(active)));
        assert!(!panel.can_resume(Capture::Packets, None));
        assert!(!panel.can_resume(
            Capture::Packets,
            Some(flame_graph::Connection { pane: 8, ..active })
        ));
        assert!(!panel.can_resume(
            Capture::Packets,
            Some(flame_graph::Connection {
                generation: 3,
                ..active
            })
        ));
        panel.close(&mut diagnostics::ControlOpen::default());
        assert!(panel.capture_return.is_none());
    }
}
