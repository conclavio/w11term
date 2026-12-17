//! Carry only a read-only viewer across verified sibling panes. The destination
//! gets new callbacks and reloads the inventory on Back.
use super::*;

pub(in crate::app::health) struct SharedView {
    kind: Kind,
    content: Content,
    compose: Option<Box<ComposeLocation>>,
}

enum Content {
    Log(Box<SharedLog>),
    Activity(Box<docker_activity::History>),
}

struct SharedLog {
    selected: (LogSource, String),
    document: log::Document,
    failures: Vec<ComposeLogFailure>,
}

// Project and service navigation contain only names, filters and page numbers.
struct ComposeLocation {
    projects: compose_projects::Projects,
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
        if self.pending()
            || self.inspection.is_some()
            || self.action_review.is_some()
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
        let content = if let Some(activity) = &self.docker_activity {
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
                || !self.permits_follow()
                || !self.can_share_log_selection()
                || !self.log.as_mut()?.prepare_for_sibling()
            {
                return None;
            }
            Content::Log(Box::new(SharedLog {
                selected: self.selected.take()?,
                document: self.log.take()?,
                failures: std::mem::take(&mut self.compose_log_failures),
            }))
        };
        let compose = self.compose_projects.take().map(|projects| {
            Box::new(ComposeLocation {
                projects,
                query: std::mem::take(&mut self.query),
                page: self.page,
            })
        });
        Some(SharedView {
            kind: self.kind,
            content,
            compose,
        })
    }

    pub(in crate::app::health) fn restore_shared_view(&mut self, view: SharedView) {
        if self.kind != view.kind || !self.listing() {
            return;
        }
        if let Some(location) = view.compose {
            self.compose_projects = Some(location.projects);
            self.query = location.query;
            self.page = location.page;
        }
        match view.content {
            Content::Log(log) => {
                self.loaded_filter = log.selected.0.journal_filter().cloned().unwrap_or_default();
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
