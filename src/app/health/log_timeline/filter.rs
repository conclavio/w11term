use super::*;
use std::sync::{OnceLock, Weak};

pub struct Job {
    query: String,
    report: Weak<Report>,
    result: OnceLock<Result<Option<Arc<[usize]>>, ()>>,
}

impl Job {
    fn new(query: String, report: &Arc<Report>) -> Self {
        Self {
            query,
            report: Arc::downgrade(report),
            result: OnceLock::new(),
        }
    }

    fn is_current(&self, query: &str, report: &Arc<Report>) -> bool {
        self.query == query && self.report.as_ptr() == Arc::as_ptr(report)
    }

    fn matches(&self) -> Option<&Arc<[usize]>> {
        self.result.get()?.as_ref().ok()?.as_ref()
    }

    pub(super) fn finish(&self, result: Result<Option<Arc<[usize]>>, ()>) {
        let _ = self.result.set(result);
    }

    pub(super) fn compute(&self, report: &Report) {
        self.finish(Ok(report.matching_entries(&self.query).map(Arc::from)));
    }
}

#[derive(Clone, Default)]
pub(super) struct Filter {
    query: String,
    running: Option<Arc<Job>>,
    accepted: Option<Arc<Job>>,
}

impl Filter {
    pub(super) fn set_query(&mut self, query: String) -> bool {
        if self.query == query {
            return false;
        }
        self.query = query;
        true
    }

    pub(super) fn matches(&self) -> Option<&[usize]> {
        self.accepted.as_deref()?.matches().map(AsRef::as_ref)
    }

    fn accepted_for(&self, report: &Arc<Report>) -> Option<&Job> {
        self.accepted
            .as_deref()
            .filter(|job| job.is_current(&self.query, report))
    }

    pub(super) fn is_running(&self, job: &Arc<Job>) -> bool {
        self.running
            .as_ref()
            .is_some_and(|running| Arc::ptr_eq(running, job))
    }

    pub(super) fn pending(&self, report: &Arc<Report>) -> bool {
        !self.query.trim().is_empty() && self.accepted_for(report).is_none()
    }

    pub(super) fn failed(&self, report: &Arc<Report>) -> bool {
        self.accepted_for(report)
            .and_then(|job| job.result.get())
            .is_some_and(Result::is_err)
    }

    pub(super) fn export_selection(&self, report: &Arc<Report>) -> Option<(&str, &Arc<[usize]>)> {
        let matches = self.accepted_for(report)?.matches()?;
        if matches.is_empty() {
            return None;
        }
        Some((&self.query, matches))
    }

    pub(super) fn advance(&mut self, report: &Arc<Report>) -> (bool, Option<Arc<Job>>) {
        let previous = self.accepted.clone();
        let completed = self.running.take_if(|job| job.result.get().is_some());
        if self.query.trim().is_empty() {
            self.accepted = None;
        } else if let Some(job) = completed.filter(|job| job.is_current(&self.query, report)) {
            self.accepted = Some(job);
        }
        let before = previous
            .as_deref()
            .and_then(Job::matches)
            .map(AsRef::as_ref);
        let changed = before != self.matches();
        if self.pending(report) && self.running.is_none() {
            let job = Arc::new(Job::new(self.query.clone(), report));
            self.running = Some(job.clone());
            return (changed, Some(job));
        }
        (changed, None)
    }

    pub(super) fn view(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = visit.clone();
        TextBox::new()
            .automation_name("Filter timeline entries")
            .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
            .placeholder_text("Filter by label, message, or source")
            .text(&self.query)
            .on_text_changed(
                ctx.callback(move |query| message(Action::Filter(visit.clone(), query))),
            )
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(name: &str) -> Arc<Report> {
        Arc::new(
            serde_json::from_value(serde_json::json!({
                "format": "w11term-ssh-log-timeline-v1",
                "query": "health",
                "files": [{ "path": name, "source": "System journal" }],
                "timeline": [
                    { "file_index": 0, "line": 1, "text": "alpha health", "timestamp": null },
                    { "file_index": 0, "line": 2, "text": "beta health", "timestamp": null }
                ],
                "match_count": 2,
                "failed_files": 0,
                "next_after_entry": null
            }))
            .unwrap(),
        )
    }

    #[test]
    fn rapid_edits_keep_committed_rows_and_only_start_the_latest_request() {
        let report = report("journal.txt");
        let mut filter = Filter::default();
        assert!(filter.set_query("alpha".into()));
        filter.advance(&report).1.unwrap().compute(&report);
        assert!(filter.advance(&report).0);
        assert_eq!(filter.matches(), Some(&[0][..]));

        assert!(filter.set_query("unrelated".into()));
        let stale = filter.advance(&report).1.unwrap();
        assert!(filter.set_query("beta".into()));
        assert!(filter.advance(&report).1.is_none());
        assert!(filter.is_running(&stale));
        assert!(filter.pending(&report));
        assert_eq!(filter.matches(), Some(&[0][..]));
        assert!(filter.export_selection(&report).is_none());

        stale.compute(&report);
        let (changed, latest) = filter.advance(&report);
        assert!(!changed);
        assert!(!filter.is_running(&stale));
        latest.unwrap().compute(&report);
        assert!(filter.advance(&report).0);
        assert!(!filter.pending(&report));
        let (query, entries) = filter.export_selection(&report).unwrap();
        assert_eq!(query, "beta");
        assert_eq!(entries.as_ref(), &[1]);
    }

    #[test]
    fn clearing_applied_filter_is_immediate_while_an_old_search_finishes() {
        let report = report("journal.txt");
        let mut filter = Filter::default();
        assert!(filter.set_query("alpha".into()));
        filter.advance(&report).1.unwrap().compute(&report);
        assert!(filter.advance(&report).0);
        assert!(filter.set_query("beta".into()));
        let stale = filter.advance(&report).1.unwrap();

        assert!(filter.set_query(" \t".into()));
        let (changed, next) = filter.advance(&report);
        assert!(changed && next.is_none());
        assert!(filter.matches().is_none());
        assert!(!filter.pending(&report));
        assert!(filter.is_running(&stale));

        stale.compute(&report);
        let (changed, next) = filter.advance(&report);
        assert!(!changed && next.is_none());
        assert!(filter.matches().is_none());
        assert!(!filter.is_running(&stale));
    }

    #[test]
    fn replacing_the_report_rechecks_the_same_query_and_equal_rows_keep_position() {
        let original = report("old.txt");
        let relinked = report("new.txt");
        let mut filter = Filter::default();
        assert!(filter.set_query("^new.txt".into()));
        let stale = filter.advance(&original).1.unwrap();

        assert!(filter.pending(&relinked));
        assert!(filter.advance(&relinked).1.is_none());
        stale.compute(&original);
        let (changed, latest) = filter.advance(&relinked);
        assert!(!changed);
        latest.unwrap().compute(&relinked);
        assert!(filter.advance(&relinked).0);
        assert_eq!(filter.matches(), Some(&[0, 1][..]));

        assert!(filter.set_query("health ^new.txt".into()));
        filter.advance(&relinked).1.unwrap().compute(&relinked);
        assert!(!filter.advance(&relinked).0);
        assert_eq!(
            filter.export_selection(&relinked).unwrap().0,
            "health ^new.txt"
        );
    }

    #[test]
    fn a_failed_current_request_settles_and_the_next_query_can_run() {
        let report = report("journal.txt");
        let mut filter = Filter::default();
        assert!(filter.set_query("alpha".into()));
        filter.advance(&report).1.unwrap().finish(Err(()));

        let (changed, next) = filter.advance(&report);
        assert!(!changed && next.is_none());
        assert!(!filter.pending(&report));
        assert!(filter.failed(&report));
        assert!(filter.export_selection(&report).is_none());

        assert!(filter.set_query("beta".into()));
        assert!(filter.pending(&report));
        assert!(!filter.failed(&report));
        filter.advance(&report).1.unwrap().compute(&report);
        assert!(filter.advance(&report).0);
        assert_eq!(filter.matches(), Some(&[1][..]));
    }
}
