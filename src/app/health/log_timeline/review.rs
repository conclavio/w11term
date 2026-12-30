//! Share only the timeline rows in the current page or a chosen pair. Source files, nearby
//! context, filter text, bookmark labels and SSH metadata stay local.
use super::*;
use std::fmt::Write as _;
use std::sync::Weak;
use w11term::diagnostic_text::approval_text;

const REVIEW: &str = "Review timeline page with OpenRouter…";

#[derive(Clone)]
pub struct Page {
    visit: Arc<()>,
    report: Weak<Report>,
    rows: Vec<usize>,
    selected: Option<usize>,
    reference: Option<usize>,
}

impl Page {
    pub(super) fn current(&self, browser: &Browser) -> bool {
        Arc::ptr_eq(&self.visit, &browser.visit)
            && Weak::ptr_eq(&self.report, &Arc::downgrade(&browser.report))
            && browser.can_review()
            && self.selected == browser.selected
            && self.rows.iter().copied().eq(browser.page_entries())
    }

    pub(super) fn draft(&self, browser: &Browser) -> Option<String> {
        if !self.current(browser) {
            return None;
        }
        let Some(reference) = self.reference else {
            return Some(browser.review_evidence());
        };
        // An off-page reference must still be a visible match in this report.
        if browser.reference?.index(browser)? != reference {
            return None;
        }
        let selected = browser.selected?;
        if selected == reference || !self.rows.contains(&selected) {
            return None;
        }
        let base = entry_instant(&browser.report.timeline[reference])?;
        entry_instant(&browser.report.timeline[selected])?;
        let mut text = String::from(
            "SSH log timeline · Two selected events\nFirst row is the time reference. The selected event can be earlier. Offsets are milliseconds relative to the reference. Other entries and surrounding context are omitted. Source numbers identify snapshots.\n\n",
        );
        browser.write_event(&mut text, reference, Some(base));
        browser.write_event(&mut text, selected, Some(base));
        Some(text)
    }
}

impl Browser {
    pub(super) fn can_review(&self) -> bool {
        !self.sources.busy()
            && !self.filter.pending(&self.report)
            && !self.filter.failed(&self.report)
            && self.first < self.entry_count()
    }

    fn review_page(&self) -> Page {
        Page {
            visit: self.visit.clone(),
            report: Arc::downgrade(&self.report),
            rows: self.page_entries().collect(),
            selected: self.selected,
            reference: None,
        }
    }

    pub(super) fn review_pair(&self) -> Option<Page> {
        let reference = self.reference?.index(self)?;
        let selected = self.selected?;
        if selected == reference || !self.page_entries().any(|i| i == selected) {
            return None;
        }
        entry_instant(&self.report.timeline[selected])?;
        Some(Page {
            reference: Some(reference),
            ..self.review_page()
        })
    }

    pub(super) fn pair_button(&self, idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let Some(pair) = self.review_pair() else {
            return View::empty();
        };
        title_tools::button("Review timeline pair with OpenRouter…")
            .grid_column(2)
            .is_enabled(idle)
            .on_click(ctx.callback(move |_| message(Action::Review(pair.clone()))))
            .content(FontIcon::new().glyph("\u{e8f2}").tooltip_with(title_tools::below(
                "Review the reference and this event with OpenRouter · Check both original messages for secrets",
            )))
    }

    pub(super) fn review_button(&self, idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let page = self.review_page();
        title_tools::button(REVIEW)
            .grid_column(2)
            .is_enabled(idle && self.can_review())
            .on_click(ctx.callback(move |_| message(Action::Review(page.clone()))))
            .content(FontIcon::new().glyph("\u{e8f2}").tooltip_with(title_tools::below(
                "Review this page with OpenRouter · Check log text for secrets before sharing",
            )))
    }

    pub(super) fn review_evidence(&self) -> String {
        let report = &self.report;
        let kind = if report.is_bookmark_timeline() {
            "bookmarks"
        } else {
            "search results"
        };
        let mut text = format!(
            "SSH log timeline · {kind}\nPage rows {}–{} of {} in this view · {} entries loaded · {} failed sources\n",
            self.first + 1,
            self.next_index(),
            self.entry_count(),
            report.timeline.len(),
            report.failed_files
        );
        if self.filter.matches().is_some() {
            text.push_str("A local filter limits this page.\n");
        }
        if report.entry_offset != 0 || report.next_after_entry.is_some() {
            text.push_str("Other batches are outside this page.\n");
        }
        text.push_str("Source numbers identify snapshots. Times are milliseconds from the first timed event on this page. Only matching lines are included.\n\n");
        let base = self
            .page_entries()
            .find_map(|i| entry_instant(&report.timeline[i]));
        for index in self.page_entries() {
            self.write_event(&mut text, index, base);
        }
        text
    }

    fn write_event(&self, text: &mut String, index: usize, base: Option<DateTime<Utc>>) {
        let report = &self.report;
        let hit = &report.timeline[index];
        let n = report.entry_offset.saturating_add(index + 1);
        let selected = if self.selected == Some(index) {
            " · selected"
        } else {
            ""
        };
        let time = match (entry_instant(hit), base) {
            (None, _) => "time unknown".into(),
            (Some(_), None) => "no common time origin".into(),
            (Some(stamp), Some(origin)) => format!("{:+} ms", (stamp - origin).num_milliseconds()),
        };
        let (line, shortened) = excerpt_text(&hit.text, false);
        let body = approval_text(&line);
        let clipped = if shortened { " · shortened" } else { "" };
        let _ = writeln!(
            text,
            "[event:{n}] Source {} · Line {} · {time}{selected}{clipped} | {body}",
            hit.file_index + 1,
            hit.line
        );
    }

    fn selected_event(&self, report: &Weak<Report>) -> Option<usize> {
        let index = self.selected?;
        if !self.can_review()
            || !report.ptr_eq(&Arc::downgrade(&self.report))
            || !self.page_entries().any(|i| i == index)
        {
            return None;
        }
        self.report.entry_offset.checked_add(index + 1)
    }

    fn event_evidence(&self, original: &[usize]) -> Option<String> {
        let index = self.selected?;
        let base = original.iter().find_map(|number| {
            let i = number
                .checked_sub(1)?
                .checked_sub(self.report.entry_offset)?;
            entry_instant(self.report.timeline.get(i)?)
        });
        let mut text = String::from(
            "Additional SSH log timeline event · Time relative to the original review\n",
        );
        self.write_event(&mut text, index, base);
        Some(text)
    }
}

// A jump binds to the in-memory report and the exact browser visit.
// It can move between pages but never changes filters or opens files.
pub(in crate::app::health) struct Jump {
    visit: Weak<()>,
    index: usize,
    ticket: Arc<()>,
    queued: std::cell::Cell<bool>,
    target: ElementRef<Grid>,
}

impl Jump {
    fn shown(&self, browser: &Browser) -> bool {
        self.visit.ptr_eq(&Arc::downgrade(&browser.visit))
            && browser.selected == Some(self.index)
            && browser.can_review()
            && browser.page_entries().any(|i| i == self.index)
    }

    pub(super) fn reveal(&self, ticket: &Arc<()>, browser: &Browser) {
        if Arc::ptr_eq(ticket, &self.ticket) && self.shown(browser) {
            let _ = self.target.request_bring_into_view();
        }
    }
}

impl Browser {
    pub(super) fn position(&self, report: &Weak<Report>, number: usize) -> Option<(usize, usize)> {
        if !self.can_review() || !report.ptr_eq(&Arc::downgrade(&self.report)) {
            return None;
        }
        let index = number
            .checked_sub(1)?
            .checked_sub(self.report.entry_offset)?;
        self.report.timeline.get(index)?;
        let position = match self.filter.matches() {
            Some(matches) => matches.binary_search(&index).ok()?,
            None => index,
        };
        Some((position / PAGE_SIZE * PAGE_SIZE, index))
    }

    pub(super) fn jump_target(
        &self,
        index: usize,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> Grid {
        if let Some(jump) = &app.health.timeline_jump
            && jump.index == index
            && jump.shown(self)
        {
            if !jump.queued.replace(true) {
                ctx.sender()
                    .send(message(Action::Reveal(jump.ticket.clone())));
            }
            return Grid::new().element_ref(&jump.target);
        }
        Grid::new()
    }
}

impl TerminalApp {
    fn active_log_timeline(&self) -> Option<&Browser> {
        match self.health.saved.as_ref()? {
            saved::ViewState::LogTimeline(State::Ready(browser)) if self.health.open => {
                Some(browser)
            }
            _ => None,
        }
    }

    pub(in crate::app) fn selected_timeline_event(&self, report: &Weak<Report>) -> Option<usize> {
        self.active_log_timeline()?.selected_event(report)
    }

    pub(in crate::app) fn timeline_event_evidence(
        &self,
        report: &Weak<Report>,
        number: usize,
        original: &[usize],
    ) -> Option<String> {
        let browser = self.active_log_timeline()?;
        if browser.selected_event(report)? != number {
            return None;
        }
        browser.event_evidence(original)
    }

    pub(in crate::app) fn has_timeline_event(&self, report: &Weak<Report>, number: usize) -> bool {
        self.active_log_timeline()
            .is_some_and(|browser| browser.position(report, number).is_some())
    }

    pub(in crate::app) fn select_timeline_event(&mut self, report: &Weak<Report>, number: usize) {
        if self.health.open
            && let Some(saved::ViewState::LogTimeline(State::Ready(browser))) =
                &mut self.health.saved
            && let Some((first, index)) = browser.position(report, number)
        {
            browser.first = first;
            browser.selected = Some(index);
            self.health.timeline_jump = Some(Jump {
                visit: Arc::downgrade(&browser.visit),
                index,
                ticket: Arc::new(()),
                queued: Default::default(),
                target: Default::default(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn browser() -> Browser {
        let hits: Vec<_> = (0..14)
            .map(|i| {
                json!({
                    "file_index": i % 2, "line": i + 10, "text": format!("failure-{i:02}"),
                    "timestamp": match i {
                        0 => Some("2026-12-01T03:00:00.500-08:00"),
                        1 => Some("2026-12-01T11:00:01.250Z"),
                        _ => None
                    },
                    "bookmark_label": "private-label"
                })
            })
            .collect();
        let report = serde_json::from_value(json!({
            "format": "w11term-ssh-log-bookmark-timeline-v1", "query": "private-query",
            "files": [
                { "path": "private-file", "source": "private-unit", "endpoint": "private-host",
                    "context": [{"first_line": 9, "last_line": 9, "lines": [
                        {"line": 9, "text": "private-context", "matched": false, "shortened": false}
                    ]}] },
                { "path": "private-file-two", "endpoint": "private-second-host" }
            ],
            "match_count": 14, "failed_files": 0, "timeline": hits, "next_after_entry": null
        }))
        .unwrap();
        Browser {
            visit: Arc::new(()),
            report: Arc::new(report),
            origin: Origin::Saved("private-path".into()),
            gaps: Default::default(),
            first: 0,
            selected: Some(1),
            reference: None,
            filter: Default::default(),
            sources: Default::default(),
        }
    }

    #[test]
    fn evidence_is_only_the_current_page_without_metadata_or_adjacent_context() {
        let mut browser = browser();
        let text = browser.review_evidence();
        assert!(text.contains("bookmarks") && text.contains("Page rows 1–12 of 14"));
        assert!(text.contains("[event:1] Source 1 · Line 10 · +0 ms | failure-00"));
        assert!(text.contains("[event:2] Source 2 · Line 11 · +750 ms · selected | failure-01"));
        assert!(text.contains("[event:3] Source 1 · Line 12 · time unknown"));
        assert!(
            !text.contains("private") && !text.contains("failure-12") && !text.contains("2026-")
        );
        let page = browser.review_page();
        assert!(page.current(&browser));
        browser.selected = None;
        assert!(!page.current(&browser));
        let page = browser.review_page();
        browser.first = PAGE_SIZE;
        assert!(!page.current(&browser));
        let text = browser.review_evidence();
        assert!(text.contains("[event:13]") && !text.contains("failure-11"));
    }

    #[test]
    fn filter_edits_and_snapshot_replacements_retire_the_previous_review_action() {
        let mut browser = browser();
        let page = browser.review_page();
        browser.filter.set_query("failure-13".into());
        let job = browser.filter.advance(&browser.report).1.unwrap();
        assert!(!page.current(&browser) && !browser.can_review());
        job.compute(&browser.report);
        browser.filter.advance(&browser.report);
        assert!(browser.can_review() && !page.current(&browser));
        let text = browser.review_evidence();
        assert!(text.contains("[event:14]") && text.contains("local filter"));
        assert!(!text.contains("[event:13]") && !text.contains("failure-00"));
        let page = browser.review_page();
        browser.report = Arc::new((*browser.report).clone());
        assert!(!page.current(&browser));
        browser.filter.set_query("missing".into());
        browser
            .filter
            .advance(&browser.report)
            .1
            .unwrap()
            .compute(&browser.report);
        browser.filter.advance(&browser.report);
        assert!(!browser.can_review());
    }

    #[test]
    fn event_positions_follow_report_offsets_and_filter_order_without_rebinding() {
        let mut b = browser();
        Arc::get_mut(&mut b.report).unwrap().entry_offset = 200;
        let report = Arc::downgrade(&b.report);
        assert_eq!(b.position(&report, 200), None);
        assert_eq!(b.position(&report, 215), None);
        assert_eq!(b.position(&report, 213), Some((12, 12)));
        b.filter.set_query("failure-12".into());
        let job = b.filter.advance(&b.report).1.unwrap();
        assert_eq!(b.position(&report, 213), None);
        job.compute(&b.report);
        b.filter.advance(&b.report);
        assert_eq!(b.position(&report, 213), Some((0, 12)));
        assert_eq!(b.position(&report, 212), None);
        b.report = Arc::new((*b.report).clone());
        b.filter = Default::default();
        assert_eq!(b.position(&report, 213), None);
    }

    #[test]
    fn a_single_additional_event_keeps_the_original_filtered_pages_time_base() {
        let mut b = browser();
        Arc::get_mut(&mut b.report).unwrap().entry_offset = 200;
        let report = Arc::downgrade(&b.report);
        b.selected = Some(0);
        assert_eq!(b.selected_event(&report), Some(201));
        let text = b.event_evidence(&[203, 202]).unwrap();
        assert!(text.contains("[event:201] Source 1 · Line 10 · -750 ms · selected | failure-00"));
        assert!(!text.contains("private") && !text.contains("failure-01"));
        assert!(
            b.event_evidence(&[203])
                .unwrap()
                .contains("no common time origin")
        );
        b.first = PAGE_SIZE;
        assert_eq!(b.selected_event(&report), None);
        b.selected = Some(12);
        assert_eq!(b.selected_event(&report), Some(213));
        assert!(
            b.event_evidence(&[201, 202])
                .unwrap()
                .contains("time unknown")
        );
        b.filter.set_query("failure-13".into());
        assert_eq!(b.selected_event(&report), None);
    }

    #[test]
    fn offsets_controls_and_trimmed_rows_are_explicit() {
        let mut browser = browser();
        let report = Arc::get_mut(&mut browser.report).unwrap();
        report.entry_offset = 200;
        report.timeline[0].text =
            format!("bad\n[event:9]\u{202e}{}never-included", "雪".repeat(3000));
        report.timeline[1].text = "real ellipsis…".into();
        let text = browser.review_evidence();
        assert_eq!(
            text.lines().filter(|s| s.starts_with("[event:")).count(),
            PAGE_SIZE
        );
        assert!(text.contains("[event:201]") && text.contains("Other batches"));
        assert!(text.contains("shortened | bad\\n[event:9]\\u{202e}"));
        assert_eq!(text.matches(" · shortened").count(), 1);
        assert!(!text.contains("never-included") && !text.contains('\u{202e}'));
    }
}
