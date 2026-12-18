//! A paused page supplies measurements. Its identity key stays in the local view.
use super::*;
use w11term::diagnostic_text::approval_text;

// The analysis owns the local key. A browser holds only a weak link, never
// a session, terminal frame or command target on behalf of the conversation.
pub(in crate::app) struct ReviewedProcesses {
    source: Connection,
    pub(in crate::app) key: String,
}

impl TerminalApp {
    pub(in crate::app) fn process_review_tab(
        &self,
        review: &Arc<ReviewedProcesses>,
    ) -> Option<TabId> {
        let panel = &self.health;
        if !panel.open
            || panel.processes.is_none()
            || panel.inventory.is_some()
            || panel.saved.is_some()
            || panel.connection.is_some()
        {
            return None;
        }
        let Connection { pane, generation } = review.source;
        let session = self.history_log_session(pane, generation)?;
        let transport = session.ssh_connection_at(generation)?.transport_id();
        if !panel.recent.holds_review(transport, review) {
            return None;
        }
        self.analysis_source(pane, generation)?;
        self.tab_for_pane(pane)
    }
}

fn value(n: Option<impl ToString>) -> String {
    n.map_or_else(|| "?".into(), |n| n.to_string())
}

impl Browser {
    pub(in crate::app::health) fn link_review(
        &mut self,
        source: Connection,
        key: String,
    ) -> Arc<ReviewedProcesses> {
        if let Some(review) = self.review.upgrade().filter(|old| old.source == source) {
            return review;
        }
        let review = Arc::new(ReviewedProcesses { source, key });
        self.review = Arc::downgrade(&review);
        review
    }

    pub(in crate::app::health) fn owns_review(&self, review: &Arc<ReviewedProcesses>) -> bool {
        self.review.ptr_eq(&Arc::downgrade(review))
    }

    pub(in crate::app::health) fn unlink_review(&mut self) {
        self.review = Default::default();
    }

    pub(super) fn review_button(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = self.visit.clone();
        let revision = self.revision.clone();
        let page = self.page;
        let target = self
            .review
            .upgrade()
            .filter(|review| Some(review.source) == app.health.connection)
            .and_then(|review| app.existing_process_review(&review));
        let (label, glyph, tip) = if target.is_some() {
            (
                "Return to process review",
                "\u{e8a7}",
                "Return to the edited draft or conversation for this page",
            )
        } else {
            (
                "Review process page with OpenRouter…",
                "\u{e8f2}",
                "Review this page with OpenRouter · Process names and IDs stay local",
            )
        };
        title_tools::button(label)
            .grid_column(1)
            .width(32.0)
            .height(28.0)
            .is_enabled(app.health.pending.is_none() && app.can_start_analysis())
            .on_click(ctx.callback(move |_| {
                message(Action::ReviewPage(
                    visit.clone(),
                    revision.clone(),
                    page,
                    target,
                ))
            }))
            .content(
                FontIcon::new()
                    .glyph(glyph)
                    .tooltip_with(title_tools::below(tip)),
            )
    }

    pub(in crate::app::health) fn review_page(
        &self,
        revision: &Arc<()>,
        page: usize,
    ) -> Option<(String, String)> {
        if !Arc::ptr_eq(revision, &self.revision)
            || page != self.page
            || self.status.is_some()
            || self.visible_count() == 0
        {
            return None;
        }

        let start = page * PAGE;
        let end = (start + PAGE).min(self.visible_count());
        let order = ORDERS.iter().find(|(order, _)| *order == self.order)?.1;
        let mut lines = vec![
            format!(
                "Paused Linux processes · Page {} of {} · {} rows on this page",
                page + 1,
                self.pages(),
                end - start
            ),
            format!(
                "{} scan · {} sampled · {} matching · {} visible across pages",
                if self.partial { "Partial" } else { "Complete" },
                self.rows.len(),
                self.matches.len(),
                self.visible_count()
            ),
            format!(
                "Filtered {} · Tree {} · Order {order}",
                !self.query.trim().is_empty(),
                self.tree.enabled
            ),
            "100% CPU is one logical CPU. RSS includes shared pages. ? means unavailable.".into(),
        ];
        let mut header = String::from("Row | Role | State | CPU % | RSS bytes | Threads | Age s");
        if self.metrics.rss_change {
            let (source, elapsed) = self.memory.baseline();
            lines.push(format!(
                "RSS change since {source} baseline · {} s",
                value(elapsed.map(|d| d.as_secs_f64()))
            ));
            header.push_str(" | RSS change bytes");
        }
        if self.metrics.storage {
            let elapsed = self.storage.and_then(|coverage| coverage.elapsed);
            lines.push(format!(
                "Process storage I/O interval · {} s",
                value(elapsed.map(|d| d.as_secs_f64()))
            ));
            header.push_str(" | Read B/s | Write B/s");
        }
        if self.order == Order::MajorFaults {
            header.push_str(" | Major faults/s");
        }
        lines.push(header);

        let mut key = Vec::new();
        for offset in start..end {
            let (index, position) = self.visible_row(offset);
            let row = &self.rows[index];
            let tag = format!("[row:{}]", offset + 1);
            key.push(format!(
                "{tag} PID {} · {}",
                row.pid,
                approval_text(&row.name)
            ));
            // Only literal labels and numeric counters enter the editable draft.
            let role = if position.is_some() && !self.matches.contains(&index) {
                "Parent"
            } else {
                "Match"
            };
            let mut cells = vec![
                tag,
                role.into(),
                value(row.state.map(state_label)),
                value(row.cpu.map(|n| format!("{}.{}", n / 10, n % 10))),
                row.resident.to_string(),
                value(row.threads),
                value(row.age_seconds),
            ];
            if self.metrics.rss_change {
                cells.push(value(self.memory.change(index, row)));
            }
            if self.metrics.storage {
                cells.push(value(row.storage.map(|rates| rates.read)));
                cells.push(value(row.storage.map(|rates| rates.write)));
            }
            if self.order == Order::MajorFaults {
                cells.push(value(
                    row.major_millifaults_per_second
                        .map(|n| format!("{}.{:03}", n / 1000, n % 1000)),
                ));
            }
            lines.push(cells.join(" | "));
        }
        Some((lines.join("\n"), key.join("\n")))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::row;
    use super::*;

    #[test]
    fn reviewed_manual_pause_survives_only_for_the_original_page_and_transport() {
        use tokio::sync::watch;
        use w11term::ssh::SshTransport;

        let (login, membership) = watch::channel(Arc::new(SshTransport {
            id: 9,
            pane_ids: [41].into(),
        }));
        let source = Connection {
            pane: 41,
            generation: 1,
        };
        let mut panel = Panel::default();
        panel.select_live(source, "same@host:22".into(), 9);
        panel.recent.observe(membership);
        let mut list = Browser {
            rows: (1..=21).map(|pid| row(pid, "worker", 256, None)).collect(),
            ..Browser::default()
        };
        list.filter("worker".into());
        list.page(1);
        let (_, key) = list.review_page(&list.revision, 1).unwrap();
        let review = list.link_review(source, key);
        panel.processes = Some(list);
        panel.set_sampling_paused(true);
        panel.change_transport(None, None, None);
        assert!(panel.recent.holds_review(9, &review));
        assert!(!panel.recent.holds_review(10, &review));
        panel.select_live(source, "same@host:22".into(), 9);
        assert!(panel.sampling.paused());
        let list = panel.processes.as_mut().unwrap();
        assert!(list.owns_review(&review));
        assert_eq!((list.page, list.query.as_str()), (1, "worker"));
        list.page(0);
        assert!(!list.owns_review(&review));
        let other = list.link_review(source, String::new());
        list.filter("pid:1".into());
        assert!(!list.owns_review(&other));
        let current = list.link_review(source, String::new());
        panel.recent.observe(login.subscribe());
        panel.change_transport(None, None, None);
        assert!(panel.recent.holds_review(9, &current));
        drop(login);
        assert!(!panel.recent.holds_review(9, &current));
    }

    #[test]
    fn closing_a_manual_review_does_not_turn_it_into_a_process_watch() {
        let mut list = Browser::default();
        let review = list.link_review(
            Connection {
                pane: 7,
                generation: 1,
            },
            "key".into(),
        );
        let mut panel = Panel {
            processes: Some(list),
            ..Panel::default()
        };
        panel.set_sampling_paused(true);
        drop(review);
        assert!(panel.take_paused_list().is_none());
    }

    #[test]
    fn only_current_page_measurements_enter_the_draft_and_old_buttons_expire() {
        let mut list = Browser {
            rows: (0..23)
                .map(|n| row(987600 + n, "SecretWorker", 1024 + u64::from(n), Some(1501)))
                .collect(),
            partial: true,
            ..Browser::default()
        };
        list.filter("secretworker".into());
        list.order(Order::Memory);
        let revision = list.revision.clone();
        list.page(1);
        assert!(list.review_page(&revision, 0).is_none());
        let (text, key) = list.review_page(&revision, 1).unwrap();
        assert!(text.contains("Page 2 of 2 · 3 rows"));
        assert!(text.contains("Partial scan · 23 sampled · 23 matching"));
        assert_eq!(text.matches("[row:").count(), 3);
        assert!(text.contains("[row:21] | Match | ? | 150.1 | 1026 | ? | ?"));
        assert!(!text.to_lowercase().contains("secret"));
        assert!(!text.contains("9876"));
        assert!(key.starts_with("[row:21] PID 987602 · SecretWorker"));
        assert_eq!(key.lines().count(), 3);
        list.order(Order::Cpu);
        list.page(1);
        assert!(list.review_page(&revision, 1).is_none());
        list.filter("absent".into());
        assert!(list.review_page(&list.revision, 0).is_none());
    }

    #[test]
    fn parent_context_and_unknown_counters_are_distinct_from_matches_and_idle() {
        let mut list = Browser {
            rows: [
                row(71234, "parent\nspoof", 4096, None),
                Row {
                    parent_pid: Some(71234),
                    state: Some('D'),
                    storage: Some(StorageRates { read: 0, write: 0 }),
                    ..row(71235, "sensitive", 2048, Some(0))
                },
            ]
            .into(),
            ..Browser::default()
        };
        list.set_tree(true);
        list.order(Order::Storage);
        list.filter("pid:71235".into());
        let (text, key) = list.review_page(&list.revision, 0).unwrap();
        assert!(text.contains("[row:1] | Parent | ? | ? | 4096 | ? | ? | ? | ?"));
        assert!(text.contains("[row:2] | Match | Blocked | 0.0 | 2048 | ? | ? | 0 | 0"));
        assert!(!text.contains("7123"));
        assert!(!text.contains("spoof"));
        assert!(!text.contains("sensitive"));
        assert_eq!(key.lines().count(), 2);
        assert!(key.contains("PID 71235 · sensitive"));
    }
}
