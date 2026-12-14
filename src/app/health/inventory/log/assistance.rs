use super::*;
use log_text::ReviewTarget;

impl Document {
    pub(super) fn review_target(&self, line: usize) -> ReviewTarget {
        ReviewTarget {
            number: self.snapshot.first + line + 1,
            first: self.snapshot.first + self.first + 1,
            timestamps: self.timestamps,
        }
    }

    fn review_excerpt(
        &self,
        visit: &Arc<()>,
        target: ReviewTarget,
        source: &str,
        clock: &str,
    ) -> Option<String> {
        if !self.matches_visit(visit) || self.review_target(self.copyable_line()?) != target {
            return None;
        }
        let last = self.snapshot.first + self.snapshot.len().min(self.first + PAGE_LINES);
        target.excerpt(source, clock, last, self.snapshot.shortened, |number| {
            self.display_entry(number - self.snapshot.first - 1)
        })
    }
}

impl TerminalApp {
    pub(in crate::app::health::inventory) fn review_health_log_entry(
        &mut self,
        visit: &Arc<()>,
        target: ReviewTarget,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(document) = self.health.searchable_log() else {
            return;
        };
        // Use fixed source labels. Endpoint, path, query, service names and
        // other user-supplied metadata do not belong in the model request.
        let (source, saved_clock) = match &self.health.saved {
            Some(saved::ViewState::Log(state)) => {
                let Some((header, _)) = state.export_source() else {
                    return;
                };
                ("Saved SSH Health log", Some(header.clock))
            }
            None => {
                let Some(connection) = self.health.connection else {
                    return;
                };
                if self
                    .history_log_session(connection.pane, connection.generation)
                    .is_none()
                {
                    return;
                }
                let Some((kind, _)) = self
                    .health
                    .inventory
                    .as_ref()
                    .and_then(|b| b.selected.as_ref())
                else {
                    return;
                };
                let label = match kind {
                    LogSource::Host(scope, _) => scope.label(),
                    LogSource::Target(InventoryTarget::Service(_), _) | LogSource::Timer(..) => {
                        "Systemd unit journal"
                    }
                    LogSource::Invocation(..) => "Systemd invocation journal",
                    LogSource::Target(InventoryTarget::Container(_), _) => "Docker container log",
                    LogSource::Compose(_) => "Docker Compose log",
                };
                (label, None)
            }
            _ => return,
        };
        let clock = export::clock_label(document.timestamps, saved_clock);
        if let Some(evidence) = document.review_excerpt(visit, target, source, clock) {
            self.review_log_entry_with_openrouter(evidence, ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpt_respects_retention_page_edges_and_stale_clicks() {
        let rows = (101..=150)
            .map(|i| format!("row {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut snapshot = Snapshot::new(&rows);
        snapshot.first = 100;
        let mut doc = Document::new(snapshot);
        doc.first = 5;
        doc.selected_line = Some(6);
        let target = doc.review_target(6);
        let visit = doc.visit();
        let excerpt =
            |doc: &Document, id| doc.review_excerpt(id, target, "System journal", "Original");
        let text = excerpt(&doc, &visit).unwrap();
        assert!(text.contains("Selected log line 107"));
        assert!(text.contains("106: row 106\n107: row 107"));
        assert!(text.ends_with("110: row 110"));
        assert!(!text.contains("row 105"));
        let other_visit = Arc::new(());
        assert!(excerpt(&doc, &other_visit).is_none());
        doc.first += 1;
        assert!(excerpt(&doc, &visit).is_none());
        doc.first -= 1;
        doc.selected_line = Some(36);
        assert!(excerpt(&doc, &visit).is_none());
        let text = doc
            .review_excerpt(&visit, doc.review_target(36), "Kernel journal", "Original")
            .unwrap();
        assert!(text.ends_with("137: row 137"));
        doc.selected_line = Some(6);
        doc.results.visible = true;
        assert!(excerpt(&doc, &visit).is_none());
    }

    #[test]
    fn long_neighbors_cannot_displace_a_late_highlight_or_forge_rows() {
        let mut rows = vec!["🦀".repeat(DISPLAY_COLUMNS + 70); 7];
        let byte = rows[3].len();
        rows[3].push_str("needle\r123: fake");
        let mut doc = Document::new(Snapshot::new(&rows.join("\n")));
        doc.selected_line = Some(3);
        doc.paused_hit = Some(Hit { line: 3, byte });
        let text = doc
            .review_excerpt(
                &doc.visit(),
                doc.review_target(3),
                "System journal",
                "Original",
            )
            .unwrap();
        assert!(text.len() <= w11term::openrouter::MAX_INPUT);
        assert!(text.contains("needle\\r123: fake"));
        assert!(text.contains("\n7: "));
        assert!(text.contains("\n4: …"));
    }
}
