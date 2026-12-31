//! Inspect one full container ID without losing the merged Compose log.
use super::*;
use chrono::{DateTime, Utc};

#[derive(Clone)]
pub struct Origin {
    document: Arc<()>,
    at: Option<DateTime<Utc>>,
    pause: Option<(Arc<()>, Option<usize>)>,
}

pub(super) fn row(
    source: &ComposeLogSource,
    status: &str,
    origin: Option<&Origin>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let id = source.id.clone();
    let label = format!("Open container logs for {}", source.name());
    let tooltip = if origin.is_some_and(|origin| origin.pause.is_some()) {
        format!(
            "Pause combined live follow and open logs for {}",
            source.name()
        )
    } else {
        label.clone()
    };
    let origin = origin.cloned();
    let button = title_tools::button(&label)
        .grid_column(1)
        .width(32.0)
        .height(32.0)
        .is_enabled(origin.is_some())
        .on_click(ctx.callback(move |_| {
            origin.as_ref().map_or(Message::ControlIdle, |origin| {
                message(Action::OpenComposeSource(origin.clone(), id.clone()))
            })
        }))
        .content(
            FontIcon::new()
                .glyph("\u{e8a5}")
                .tooltip_with(title_tools::below(tooltip)),
        );
    Grid::new()
        .columns([GridLength::STAR, GridLength::Auto])
        .column_spacing(4.0)
        .children((
            caption(&format!("{} · {}{status}", source.name(), source.id.full()))
                .is_text_selection_enabled(true)
                .vertical_alignment(VerticalAlignment::Center),
            button,
        ))
}

impl Browser {
    pub(super) fn compose_source_origin(&self) -> Option<Origin> {
        let log = self.log.as_ref()?;
        if !matches!(self.selected, Some((LogSource::Compose(_), _)))
            || !self.started
            || !self.can_filter_journal()
            || self.return_browser.is_some()
            || self.deferred_follow.is_some()
            || self.resume_follow_on_load
            || log.reading_snapshot()
        {
            return None;
        }
        Some(Origin {
            document: log.visit(),
            at: log.related_time(),
            pause: log.pause_target(),
        })
    }

    fn verified_source(&self, origin: &Origin, id: &ContainerId) -> Option<ComposeLogSource> {
        let current = self.compose_source_origin()?;
        if !Arc::ptr_eq(&origin.document, &current.document)
            || origin.at != current.at
            || origin.pause.is_some() != current.pause.is_some()
        {
            return None;
        }
        let (LogSource::Compose(sources), _) = self.selected.as_ref()? else {
            return None;
        };
        // Names can be reused. Resolve against the exact sources of this
        // document, even if the inventory or the service roster has changed.
        sources.iter().find(|source| &source.id == id).cloned()
    }

    fn source_log(&self, source: ComposeLogSource) -> Option<Browser> {
        let log = self.log.as_ref()?;
        if log.active_follow().is_some() {
            return None;
        }
        let at = log.related_time();
        let mut child = Browser {
            direct: true,
            return_label: if self.compose_service().is_some() {
                "Back to Compose service logs"
            } else {
                "Back to Compose project logs"
            },
            // A failed query may have left a different range in the editor.
            start_range: self
                .history
                .loaded
                .or_else(|| at.and_then(LogRange::around_sample)),
            ..Self::new(Kind::Docker)
        }
        .with_event(at);
        let name = source.name().to_owned();
        child.select_target_log(InventoryTarget::Container(source.id), name);
        Some(child)
    }
}

impl TerminalApp {
    pub(super) fn open_compose_source(
        &mut self,
        origin: Origin,
        id: ContainerId,
        ctx: &ComponentContext<Self>,
    ) {
        // Check the live owner before pausing a stream. The inventory worker
        // will check the same connection generation when it issues the read.
        let Some((owner, session)) = self.health.connection.zip(self.health_log_session()) else {
            return;
        };
        if session.pane_id != owner.pane
            || session.health_connection_generation() != Some(owner.generation)
        {
            return;
        }
        let Some(parent) = self.health.inventory.as_mut() else {
            return;
        };
        let Some(source) = parent.verified_source(&origin, &id) else {
            return;
        };
        if let Some((ticket, line)) = origin.pause {
            // Reuse Pause follow's query ticket and last visible match. A stale
            // filter or an evicted line leaves follow active and cancels the jump.
            if let Some(log) = &mut parent.log {
                log.update(
                    &origin.document,
                    log::Action::PauseFollow(ticket, line),
                    ctx,
                );
            }
        }
        if let Some(child) = parent.source_log(source) {
            self.open_log_from_inspection(child);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(at: Option<DateTime<Utc>>) -> (Browser, ContainerId) {
        let gateway = ContainerId::parse(format!("{}1", "a".repeat(63))).unwrap();
        let worker = ContainerId::parse(format!("{}2", "a".repeat(63))).unwrap();
        let sources = Arc::from([
            ComposeLogSource::new(gateway, "web"),
            ComposeLogSource::new(worker.clone(), "web-shadow"),
        ]);
        let mut parent = Browser::new(Kind::Docker);
        parent.select_log(LogSource::Compose(sources), "edge-prod".into());
        parent.started = true;
        log::Capture::compose(
            "2026-07-01T00:02:00.000000002Z [web-shadow] saved",
            false,
            at,
        )
        .install(&mut parent.log);
        (parent, worker)
    }

    fn assert_request(
        parent: &Browser,
        id: &ContainerId,
        expected_range: Option<LogRange>,
        expected_time: Option<DateTime<Utc>>,
    ) {
        let origin = parent.compose_source_origin().unwrap();
        let source = parent.verified_source(&origin, id).unwrap();
        let mut child = parent.source_log(source).unwrap();
        assert!(child.direct && child.deferred_follow.is_none() && !child.resume_follow_on_load);
        assert!(child.compose_source_origin().is_none());
        let Some(Request::Log(LogSource::Target(InventoryTarget::Container(target), _), range, at)) =
            child.next_request()
        else {
            panic!("expected one container log request");
        };
        assert_eq!(&target, id);
        assert_eq!(range, expected_range);
        assert_eq!(at, expected_time);
        assert!(child.next_request().is_none());
        assert!(parent.log.as_ref().unwrap().matches_visit(&origin.document));
    }

    #[test]
    fn compose_source_uses_recent_logs_or_the_displayed_range_and_precise_event() {
        let (mut parent, id) = fixture(None);
        assert_request(&parent, &id, None, None);
        let at = "2026-07-01T00:02:00.000000002Z"
            .parse::<DateTime<Utc>>()
            .unwrap();
        let range = LogRange::centered_on(at, 17).unwrap();
        parent.history.loaded = Some(range);
        assert_request(&parent, &id, Some(range), None);

        let (mut parent, id) = fixture(Some(at));
        assert_request(&parent, &id, LogRange::around_sample(at), Some(at));
        parent.history.loaded = Some(range);
        parent.history.requested = range.next_window();
        parent.error = Some("refresh failed".into());
        assert_request(&parent, &id, Some(range), Some(at));
    }

    #[test]
    fn compose_source_rejects_stale_documents_unlisted_ids_and_busy_views() {
        let (mut parent, id) = fixture(None);
        let stale = parent.compose_source_origin().unwrap();
        let missing = ContainerId::parse(format!("{}3", "a".repeat(63))).unwrap();
        assert!(parent.verified_source(&stale, &missing).is_none());
        parent
            .log
            .as_mut()
            .unwrap()
            .replace(log::Snapshot::new("refreshed"));
        assert!(parent.verified_source(&stale, &id).is_none());
        let current = parent.compose_source_origin().unwrap();
        let mut moved = current.clone();
        moved.at = Some(DateTime::UNIX_EPOCH);
        assert!(parent.verified_source(&moved, &id).is_none());
        parent.history.update(history::Action::Open(None));
        assert!(parent.verified_source(&current, &id).is_none());
        parent.history.update(history::Action::Cancel);
        parent.deferred_follow = Some(current.document.clone());
        assert!(parent.verified_source(&current, &id).is_none());
        parent.deferred_follow = None;
        parent.return_browser = Some(Box::new(Browser::new(Kind::Docker)));
        assert!(parent.verified_source(&current, &id).is_none());
    }
}
