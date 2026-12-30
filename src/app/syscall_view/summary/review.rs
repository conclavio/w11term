//! Model evidence is limited to the displayed page and applied summary totals.
//! The trace, file names, process identifiers and original calls stay local.
use super::*;
use std::sync::Weak;

#[derive(Clone)]
pub struct Target {
    summary: Weak<Summary>,
    sort: SummarySort,
    page: usize,
    row: usize,
}

impl TerminalApp {
    pub(super) fn open_timing_review(
        &mut self,
        tab: TabId,
        target: Target,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(tab) {
            return;
        }
        let ready = self.can_start_analysis();
        let Some(page) = self.summary_input(tab) else {
            return;
        };
        if !page.timing.matches_review(&target) {
            return;
        }
        if !ready {
            page.status = Some(
                "Finish the open analysis or close its editor before reviewing timings.".into(),
            );
            return;
        }
        let thread_only = page
            .loaded
            .as_ref()
            .is_some_and(|trace| trace.captured_thread().is_some());
        if let Some(text) = page.timing.timing_review(thread_only) {
            page.status = None;
            self.review_syscall_summary(tab, text, target.summary, target.sort, ctx);
        }
    }

    pub(in crate::app) fn timing_review_live(&self, tab: TabId, summary: &Weak<Summary>) -> bool {
        let Some(Page::SyscallTrace(page)) = self.tabs.get(tab).map(|t| &t.page) else {
            return false;
        };
        page.pending.is_none()
            && !page.capture.open
            && !page.comparison.open
            && page.timing.open
            && page
                .timing
                .ranked
                .as_ref()
                .is_some_and(|ranked| summary.ptr_eq(&Arc::downgrade(&ranked.summary)))
    }

    pub(in crate::app) fn reveal_timing_row(
        &mut self,
        tab: TabId,
        summary: &Weak<Summary>,
        sort: SummarySort,
        rank: usize,
        ctx: &ComponentContext<Self>,
    ) {
        if !self.timing_review_live(tab, summary) {
            return;
        }
        let Some(page) = self.syscall_page(tab) else {
            return;
        };
        let Some(ranked) = &page.timing.ranked else {
            return;
        };
        if !(1..=ranked.order.len()).contains(&rank) {
            return;
        }
        let pid = ranked.summary.pid;
        page.timing.tail = None;
        if ranked.sort == sort {
            page.timing.focus_rank(rank - 1);
        } else {
            // Use the same live summary and recompute the reviewed sort off
            // the UI thread. The editable PID may contain an unapplied change.
            self.rank_syscalls(tab, pid, sort, rank - 1, ctx);
        }
        self.tabs.select(tab);
        self.sync_selection(ctx);
        self.activate(ctx);
    }
}

impl ViewState {
    fn review_target(&self) -> Option<Target> {
        let (summary, row) = self.selection()?;
        Some(Target {
            summary: Arc::downgrade(summary),
            sort: self.ranked.as_ref()?.sort,
            page: self.page,
            row,
        })
    }

    fn matches_review(&self, target: &Target) -> bool {
        self.review_target().is_some_and(|current| {
            current.summary.ptr_eq(&target.summary)
                && current.sort == target.sort
                && current.page == target.page
                && current.row == target.row
        })
    }

    pub(super) fn timing_review_button(
        &self,
        tab: TabId,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some(target) = self.review_target() else {
            return View::empty();
        };
        Button::new()
            .grid_column(1)
            .is_enabled(idle)
            .on_click(ctx.callback(move |_| message(Action::Review(tab, target.clone()))))
            .content("Review timing summary…")
            .tooltip_with(title_tools::below("Preview counts and durations for this page and the applied scope. Raw calls, paths and process IDs stay local."))
    }

    fn timing_review(&self, thread_only: bool) -> Option<String> {
        let ranked = self.ranked.as_ref()?;
        let start = self.page.checked_mul(ROWS)?;
        let remaining = ranked.order.get(start..)?;
        let rows = &remaining[..remaining.len().min(ROWS)];
        if self.selected >= rows.len() {
            return None;
        }
        let (summary, selected) = self.selection()?;
        let (sort, _, _) = SummarySort::CHOICES
            .iter()
            .find(|(_, _, value)| *value == ranked.sort)?;
        let scope = review_scope(summary, thread_only);
        let mut text = format!(
            "Linux syscall timing summary\n{scope} · {sort} · Page {} of {} · {} of {} syscall names shown\n\
             Entire scope · {} calls · {} timed · {} errors · {} incomplete · {} other events",
            self.page + 1,
            ranked.order.len().div_ceil(ROWS),
            rows.len(),
            ranked.order.len(),
            summary.calls,
            summary.timed_calls,
            summary.errors,
            summary.incomplete_calls,
            summary.other_events,
        );
        if summary.timed_calls > 0 {
            write!(text, " · total {} ms", millis(summary.total_ns)).ok()?;
        } else {
            text.push_str(" · timing unavailable");
        }
        text.push_str("\nOnly timed calls contribute to durations. Call durations may overlap.");

        // At most ROWS validated names of up to 80 ASCII bytes, with fixed
        // labels and numeric counters. Never append arguments or errno text.
        for (offset, &index) in rows.iter().enumerate() {
            let row = summary.rows.get(index)?;
            write!(
                text,
                "\n[syscall:{}] {} · {} calls · {} timed · {} errors · {} incomplete",
                start + offset + 1,
                row.syscall,
                row.calls,
                row.timing.as_ref().map_or(0, |time| time.calls),
                row.errors,
                row.incomplete_calls,
            )
            .ok()?;
            if let Some(time) = &row.timing {
                write!(
                    text,
                    " · total {} ms · {} · max {} ms",
                    millis(time.total_ns),
                    distribution(time),
                    millis(u128::from(time.max_ns)),
                )
                .ok()?;
            } else {
                text.push_str(" · timing unavailable");
            }
            if index == selected {
                text.push_str(" · selected");
            }
        }
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(records: &str, pid: Option<u32>, sort: SummarySort) -> ViewState {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("private-recording.strace");
        std::fs::write(&file, records).unwrap();
        let summary = Arc::new(Trace::open(vec![file]).unwrap().summarize(pid));
        let order = summary.order(sort);
        ViewState {
            open: true,
            ranked: Some(Ranked {
                summary,
                order,
                sort,
            }),
            ..ViewState::default()
        }
    }

    #[test]
    fn queued_review_is_bound_to_the_applied_summary_sort_and_selection() {
        let records = "read(0, \"\", 1) = 0\nclose(3) = 0\n";
        let mut state = view(records, None, SummarySort::Calls);
        let target = state.review_target().unwrap();
        state.pid = "126".into();
        assert!(state.matches_review(&target));
        state.selected = 1;
        assert!(!state.matches_review(&target));
        state.selected = 0;
        state.ranked.as_mut().unwrap().sort = SummarySort::P95;
        assert!(!state.matches_review(&target));
        assert!(!view(records, None, SummarySort::Calls).matches_review(&target));
    }

    #[test]
    fn review_uses_applied_scope_and_keeps_original_evidence_local() {
        let records = concat!(
            "43872 execve(\"/bin/private-command\", [\"request-key\"], NULL) = 0\n",
            "43872 read(3</tmp/secret>, \"payload\", 7) = 7 <0.000000>\n",
            "43872 read(3, \"\", 1) = -1 EIO (private-message) <0.000003>\n",
            "43872 read(3, \"\", 1) = 0 <0.000000001>\n",
            "43872 close(3) = 0 <0.000000>\n",
            "43872 write(4,  <unfinished ...>\n",
            "92467 openat(AT_FDCWD, \"/tmp/other\", O_RDONLY) = 3 <1.0>\n",
        );
        let mut state = view(records, Some(43872), SummarySort::P95);
        state.pid = "92467".into();
        let text = state.timing_review(false).unwrap();
        assert!(text.starts_with(
            "Linux syscall timing summary\nOne process · 95th percentile · Page 1 of 1"
        ));
        assert!(text.contains("Entire scope · 6 calls · 4 timed · 1 errors · 1 incomplete"));
        let rows = text
            .lines()
            .filter(|s| s.starts_with("[syscall:"))
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 4);
        assert_eq!(
            rows[0],
            "[syscall:1] read · 3 calls · 3 timed · 1 errors · 0 incomplete · total 0.003001 ms · p50 0.000001 ms · p95 0.003 ms · p99 0.003 ms · max 0.003 ms · selected"
        );
        assert!(rows[1].starts_with("[syscall:2] close · 1 calls · 1 timed"));
        assert!(rows[1].contains("p95 0.000 ms"));
        assert!(rows[2].ends_with("0 incomplete · timing unavailable"));
        assert!(rows[3].ends_with("1 incomplete · timing unavailable"));
        for hidden in [
            "43872",
            "92467",
            "openat",
            "/",
            "private",
            "request-key",
            "payload",
            "EIO",
        ] {
            assert!(!text.contains(hidden), "{hidden} in {text}");
        }
    }

    #[test]
    fn thread_review_explains_scope_without_naming_the_task() {
        let records = "43872 close(3) = 0 <0.000003>\n";
        for filter in [None, Some(43872)] {
            let state = view(records, filter, SummarySort::Calls);
            let text = state.timing_review(true).unwrap();
            assert!(text.starts_with("Linux syscall timing summary\nOne thread · Call count"));
            assert!(!text.contains("43872") && !text.contains("PID") && !text.contains("TID"));
        }
    }

    #[test]
    fn review_tags_only_the_displayed_page_and_preserves_rank_numbers() {
        let mut records = String::new();
        for index in 0..ROWS + 2 {
            writeln!(records, "call{index:03}() = 0").unwrap();
        }
        let mut state = view(&records, None, SummarySort::Calls);
        state.pid = "56789".into();
        state.page = 1;
        state.selected = 1;
        let text = state.timing_review(false).unwrap();
        assert!(
            text.contains("All processes · Call count · Page 2 of 2 · 2 of 50 syscall names shown")
        );
        assert!(text.contains("Entire scope · 50 calls · 0 timed"));
        assert!(!text.contains("56789") && !text.contains("call047") && !text.contains("0.000 ms"));
        assert_eq!(text.matches("[syscall:").count(), 2);
        assert!(text.contains("[syscall:49] call048"));
        assert!(
            text.lines()
                .last()
                .unwrap()
                .starts_with("[syscall:50] call049")
        );
        assert!(text.ends_with(" · selected"));
        assert_eq!(text.matches(" · selected").count(), 1);
        state.selected = 2;
        assert!(state.timing_review(false).is_none());
        assert!(
            view(&records, Some(56789), SummarySort::Calls)
                .timing_review(false)
                .is_none()
        );
    }

    #[test]
    fn full_page_of_long_names_and_large_timings_fits_the_smallest_input() {
        let mut records = String::new();
        for index in 0..ROWS + 1 {
            writeln!(records, "call{index:076}() = 0 <18446744073.709551615>").unwrap();
        }
        let state = view(&records, None, SummarySort::Total);
        let text = state.timing_review(false).unwrap();
        assert_eq!(text.matches("[syscall:").count(), ROWS);
        assert_eq!(text.matches("p95 18446744073709.551615 ms").count(), ROWS);
        assert!(text.len() <= 16 * 1024);
    }
}
