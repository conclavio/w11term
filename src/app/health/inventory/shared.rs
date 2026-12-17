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
                || self.compose_projects.is_some()
                || !matches!(
                    self.selected,
                    Some((LogSource::Host(..) | LogSource::Target(..), _))
                )
                || !self.log.as_mut()?.prepare_for_sibling()
            {
                return None;
            }
            Content::Log(Box::new(SharedLog {
                selected: self.selected.take()?,
                document: self.log.take()?,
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
