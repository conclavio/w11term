//! Carry only a read-only viewer across verified sibling panes. The destination
//! gets new callbacks and reloads the inventory on Back.
use super::*;

pub(in crate::app::health) struct SharedView {
    kind: Kind,
    content: Content,
    location: Option<Box<ListLocation>>,
}

enum Content {
    Log(Box<SharedLog>),
    Activity(Box<docker_activity::History>),
    Timers(Box<timers::Picker>),
    Ranking {
        panel: Box<docker_usage_ranking::Panel>,
        current: Option<Box<inspection::Inspection>>,
    },
    Inspection {
        current: Box<inspection::Inspection>,
        path: Vec<inspection::Inspection>,
    },
}

struct SharedLog {
    selected: (LogSource, String),
    document: log::Document,
    range: Option<LogRange>,
    event: Option<chrono::DateTime<chrono::Utc>>,
    failures: Vec<ComposeLogFailure>,
}

// Preserve the exact comparison scope, including temporary filters that
// can differ from the connection's normal container list preferences.
struct ListLocation {
    projects: Option<compose_projects::Projects>,
    query: String,
    page: usize,
}

impl Browser {
    pub(in crate::app::health) fn active_follow(&self) -> Option<&LogFollow> {
        if let Some(activity) = &self.docker_activity {
            return activity.active_follow();
        }
        self.log.as_ref()?.active_follow()
    }

    fn can_share_log_selection(&self) -> bool {
        let Some((source, _)) = &self.selected else {
            return false;
        };
        if self.history.loaded.is_some() {
            // Move only a completed, unchanged capture. A pending retry, edit
            // or different filter still belongs to the shell that requested it.
            if self.history.editing()
                || self.history.requested != self.history.loaded
                || self.error.is_some()
                || source
                    .journal_filter()
                    .is_some_and(|filter| filter != &self.loaded_filter)
            {
                return false;
            }
        } else if !self.permits_follow() {
            return false;
        }
        if self.compose_projects.is_none() {
            return matches!(source, LogSource::Host(..) | LogSource::Target(..));
        }
        if self.kind != Kind::Docker
            || self.compose_project().is_none()
            || self.shows_compose_services()
        {
            return false;
        }
        match source {
            LogSource::Compose(sources) => (1..=COMPOSE_LOG_CONTAINERS).contains(&sources.len()),
            LogSource::Target(InventoryTarget::Container(_), _) => true,
            _ => false,
        }
    }

    pub(in crate::app::health) fn take_shared_view(&mut self) -> Option<SharedView> {
        if self.action_review.is_some()
            || self.docker_catalog.is_some()
            || self.direct
            || self.process.is_some()
            || self.return_browser.is_some()
            || self.start_range.is_some()
            || self.interval_services.is_some()
            || self.return_label != "Back to Health"
        {
            return None;
        }
        let content = if self.docker_usage_ranking.is_some() {
            if self.kind != Kind::Docker
                || !self.list_or_usage_ranking()
                || self.timers.is_some()
                || !self.inspection_path.is_empty()
                || self.shows_compose_index()
                || self.shows_compose_services()
            {
                return None;
            }
            let panel = self.docker_usage_ranking.as_mut()?;
            let pending = self.pending.as_ref().map(|pending| &pending.request);
            if let Some(current) = &mut self.inspection {
                let (id, _) = current.current_container()?;
                panel.name(id)?;
                if !current.prepare_for_sibling(pending) {
                    return None;
                }
            } else if !panel.prepare_for_sibling(pending) {
                return None;
            }
            self.pending = None;
            Content::Ranking {
                panel: Box::new(self.docker_usage_ranking.take()?),
                current: self.inspection.take().map(Box::new),
            }
        } else if self.inspection.is_some() {
            if !self.listing() || self.timers.is_some() {
                return None;
            }
            let ready = match self.kind {
                Kind::Docker => {
                    self.inspection_path.is_empty()
                        && !self.shows_compose_index()
                        && !self.shows_compose_services()
                        && self.inspection.as_mut()?.prepare_for_sibling(
                            self.pending.as_ref().map(|pending| &pending.request),
                        )
                }
                Kind::Systemd => {
                    !self.pending()
                        && self.inspection.as_mut()?.prepare_service_for_sibling()
                        && self
                            .inspection_path
                            .iter_mut()
                            .all(inspection::Inspection::prepare_service_for_sibling)
                }
            };
            if !ready {
                return None;
            }
            self.pending = None;
            Content::Inspection {
                current: Box::new(self.inspection.take()?),
                path: std::mem::take(&mut self.inspection_path),
            }
        } else if self.pending() {
            return None;
        } else if self.timers.is_some() {
            if self.kind != Kind::Systemd
                || !self.listing()
                || self.compose_projects.is_some()
                || !self.inspection_path.is_empty()
                || !self.timers.as_mut()?.prepare_for_sibling()
            {
                return None;
            }
            Content::Timers(Box::new(self.timers.take()?))
        } else if let Some(activity) = &self.docker_activity {
            if self.kind != Kind::Docker || self.shows_compose_services() {
                return None;
            }
            match (self.compose_projects.as_ref(), activity.scope()) {
                (None, None) => {}
                (Some(_), Some(scope))
                    if self.compose_project() == Some(scope.project())
                        && self.compose_service() == scope.service() => {}
                _ => return None,
            }
            if !self.docker_activity.as_mut()?.prepare_for_sibling() {
                return None;
            }
            Content::Activity(Box::new(self.docker_activity.take()?))
        } else {
            if !self.started
                || !self.can_share_log_selection()
                || !self.log.as_mut()?.prepare_for_sibling(self.history.loaded)
            {
                return None;
            }
            Content::Log(Box::new(SharedLog {
                selected: self.selected.take()?,
                document: self.log.take()?,
                range: self.history.loaded,
                event: self.history.event,
                failures: std::mem::take(&mut self.compose_log_failures),
            }))
        };
        let location = (self.compose_projects.is_some()
            || matches!(content, Content::Ranking { .. }))
        .then(|| {
            Box::new(ListLocation {
                projects: self.compose_projects.take(),
                query: std::mem::take(&mut self.query),
                page: self.page,
            })
        });
        Some(SharedView {
            kind: self.kind,
            content,
            location,
        })
    }

    pub(in crate::app::health) fn restore_shared_view(&mut self, view: SharedView) {
        if self.kind != view.kind || !self.listing() {
            return;
        }
        if let Some(location) = view.location {
            self.compose_projects = location.projects;
            self.query = location.query;
            self.page = location.page;
        }
        match view.content {
            Content::Ranking { panel, current } => {
                self.docker_usage_ranking = Some(*panel);
                self.inspection = current.map(|view| *view);
            }
            Content::Timers(timers) => self.timers = Some(*timers),
            Content::Inspection { current, path } => {
                self.inspection = Some(*current);
                self.inspection_path = path;
            }
            Content::Log(log) => {
                self.loaded_filter = log.selected.0.journal_filter().cloned().unwrap_or_default();
                self.history.requested = log.range;
                self.history.event = log.event;
                self.history.loaded = log.range;
                self.selected = Some(log.selected);
                self.log = Some(log.document);
                self.compose_log_failures = log.failures;
                self.started = true;
            }
            Content::Activity(activity) => {
                // The activity owns its read state. Leave the parent list
                // unstarted until the operator returns to it.
                self.docker_activity = Some(*activity);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docker_inspector() -> (Browser, ContainerId) {
        let id = ContainerId::parse("a".repeat(64)).unwrap();
        let mut browser = Browser::new(Kind::Docker);
        browser.inspection = Some(inspection::Inspection::new(
            InventoryTarget::Container(id.clone()),
            "web".into(),
        ));
        let request = browser.next_request().unwrap();
        let details = serde_json::from_value(serde_json::json!({
            "id": id.full(), "name": "/web", "status": "running", "mounts": [], "networks": [],
            "restart_policy": "no", "restart_max_retries": 0, "auto_remove": false
        }))
        .unwrap();
        let inspector = browser.inspection.as_mut().unwrap();
        inspector.finish(
            &request,
            Ok(Data::Details(inspection::Details::Container(details))),
        );
        inspector.monitor_usage(true);
        let usage = serde_json::from_value(serde_json::json!({
            "ID": id.full(), "CPUPerc": "218.75%", "MemUsage": "32MiB / 256MiB", "MemPerc": "12.50%"
        }))
        .unwrap();
        let poll = inspector.next_request().unwrap();
        inspector.finish(&poll, Ok(Data::ContainerUsage(Some(usage))));
        (browser, id)
    }

    #[test]
    fn review_keeps_one_reading_until_a_new_poll_or_inspection_even_for_equal_values() {
        let (mut browser, id) = docker_inspector();
        let inspector = browser.inspection.as_mut().unwrap();
        let live = inspector.analysis_snapshot().unwrap().1;
        assert!(!live.contains("218.75%"));
        inspector.monitor_usage(false);
        let paused = inspector.analysis_snapshot().unwrap().1;
        assert!(paused.contains("218.75%"));
        assert!(Arc::ptr_eq(
            &paused,
            &inspector.analysis_snapshot().unwrap().1
        ));
        inspector.refresh();
        assert!(inspector.analysis_snapshot().is_none());
        let request = inspector.next_request().unwrap();
        let details = serde_json::from_value(serde_json::json!({
            "id": id.full(), "name": "/web", "status": "running", "mounts": [], "networks": [],
            "restart_policy": "no", "restart_max_retries": 0, "auto_remove": false
        }))
        .unwrap();
        inspector.finish(
            &request,
            Ok(Data::Details(inspection::Details::Container(details))),
        );
        let refreshed = inspector.analysis_snapshot().unwrap().1;
        assert_eq!(paused, refreshed);
        assert!(!Arc::ptr_eq(&paused, &refreshed));
        inspector.finish(&Request::ContainerUsage(id), Err("lost sample".into()));
        assert!(!inspector.analysis_snapshot().unwrap().1.contains("218.75%"));
    }

    #[test]
    fn sibling_retires_the_usage_read_and_old_actions_but_keeps_the_peak() {
        let (mut browser, id) = docker_inspector();
        let inspector = browser.inspection.as_ref().unwrap();
        let old = inspector.visit.clone();
        let metric = container_details::UsageMetric::Cpu;
        let peak = inspector.container_usage_log_target(&old, metric).unwrap();
        let (cancel, mut canceled) = oneshot::channel();
        let ticket = Arc::new(());
        browser.pending = Some(Pending {
            ticket: ticket.clone(),
            request: Request::ContainerUsage(id.clone()),
            _cancel: cancel,
            refresh: None,
        });
        let view = browser.take_shared_view().unwrap();
        assert!(matches!(
            canceled.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        let mut sibling = Browser::new(Kind::Docker);
        sibling.restore_shared_view(view);
        assert!(sibling.finish_request(&ticket, true).is_none());
        assert!(sibling.next_request().is_none());
        let inspector = sibling.inspection.as_mut().unwrap();
        assert!(inspector.container_shell_target(&old).is_none());
        assert!(inspector.container_usage_log_target(&old, metric).is_none());
        assert_eq!(
            inspector.container_shell_target(&inspector.visit),
            Some((&id, "web"))
        );
        assert_eq!(
            inspector.container_usage_log_target(&inspector.visit, metric),
            Some(peak)
        );
        inspector.open_container_restart_policy(&old);
        assert!(inspector.showing_details());
        inspector.open_container_restart_policy(&inspector.visit.clone());
        assert!(inspector.editing_container_restart_policy());
        assert!(sibling.take_shared_view().is_none());
    }

    #[test]
    fn sibling_container_details_resume_the_compose_list_but_exclude_nested_owners() {
        let (mut browser, id) = docker_inspector();
        browser.compose_projects.get_or_insert_default().select(
            "edge-prod".into(),
            "edge".into(),
            0,
        );
        browser.query = "gateway".into();
        let mut sibling = Browser::new(Kind::Docker);
        sibling.restore_shared_view(browser.take_shared_view().unwrap());
        assert!(sibling.next_request().is_none());
        let parent = sibling.inspection.take().unwrap();
        assert_eq!(sibling.query, "gateway");
        assert_eq!(sibling.compose_project(), Some("edge-prod"));
        assert!(matches!(
            sibling.next_request(),
            Some(Request::Inventory(Kind::Docker))
        ));

        let (mut browser, _) = docker_inspector();
        browser.inspection_path.push(parent);
        assert!(browser.take_shared_view().is_none());
        browser.inspection_path.clear();
        browser.select_target_log(InventoryTarget::Container(id), "web".into());
        assert!(browser.take_shared_view().is_none());
    }

    #[test]
    fn shared_compose_snapshots_keep_source_ids_and_failures_until_back() {
        let gateway = ContainerId::parse("a".repeat(64)).unwrap();
        let worker = ContainerId::parse("b".repeat(64)).unwrap();
        let sources = Arc::from([
            ComposeLogSource::new(gateway, "gateway"),
            ComposeLogSource::new(worker.clone(), "worker"),
        ]);
        let mut browser = Browser::new(Kind::Docker);
        browser.select_log(LogSource::Compose(Arc::clone(&sources)), "edge-prod".into());
        browser.started = true;
        browser.log = Some(log::Document::new(log::Snapshot::new("[gateway] ready")));
        browser.compose_log_failures.push(ComposeLogFailure {
            id: worker,
            diagnostic: "unavailable".into(),
        });
        assert!(browser.take_shared_view().is_none());
        let projects = browser.compose_projects.get_or_insert_default();
        projects.select("edge-prod".into(), "state:running".into(), 1);
        browser.query = "edge".into();

        let mut sibling = Browser::new(Kind::Docker);
        sibling.restore_shared_view(browser.take_shared_view().unwrap());
        assert!(sibling.log.is_some() && sibling.next_request().is_none());
        assert!(
            matches!(&sibling.selected, Some((LogSource::Compose(selected), _)) if Arc::ptr_eq(selected, &sources))
        );
        assert_eq!(sibling.compose_log_failures[0].id, sources[1].id);
        assert_eq!(sibling.compose_log_failures[0].diagnostic, "unavailable");
        sibling.return_to_listing();
        assert!(sibling.compose_log_failures.is_empty());
        assert_eq!(sibling.query, "edge");
        assert_eq!(sibling.compose_project(), Some("edge-prod"));
        assert!(matches!(
            sibling.next_request(),
            Some(Request::Inventory(Kind::Docker))
        ));
    }
}
