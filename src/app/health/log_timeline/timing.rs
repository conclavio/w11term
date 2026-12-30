//! Elapsed times are a local view over the same timeline search or saved report.
//! Carry the instant across batches without retaining any log messages.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Reference {
    number: usize,
    file: usize,
    line: NonZeroUsize,
    at: DateTime<Utc>,
}

// Seconds on either side of the reference. Zero means all recorded times.
const WINDOWS: [(&str, i64); 5] = [
    ("All times", 0),
    ("±5 s", 5),
    ("±30 s", 30),
    ("±5 min", 300),
    ("±1 h", 3600),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Window {
    reference: Reference,
    seconds: i64,
}

impl Window {
    pub(super) fn contains(self, hit: &Hit) -> bool {
        entry_instant(hit).is_some_and(|t| {
            (t - self.reference.at).abs() <= chrono::TimeDelta::seconds(self.seconds)
        })
    }

    // Keep the filtered export self-describing without copying a hidden event.
    pub(super) fn label(self, query: &str) -> String {
        let time = format!(
            "Within {} s of event {}",
            self.seconds, self.reference.number
        );
        if query.trim().is_empty() {
            time
        } else {
            format!("{time} · {query}")
        }
    }
}

#[derive(Clone, Copy)]
enum Change {
    Window(i64),
    Measure(usize),
    Go,
    Clear,
}

pub struct Action {
    visit: Arc<()>,
    previous: Option<Reference>,
    change: Change,
}

impl Reference {
    fn from_entry(report: &Report, index: usize) -> Option<Self> {
        let hit = report.timeline.get(index)?;
        Some(Self {
            number: report.entry_offset.checked_add(index + 1)?,
            file: hit.file_index,
            line: hit.line,
            at: entry_instant(hit)?,
        })
    }

    fn elapsed(&self, hit: &Hit) -> String {
        entry_instant(hit).map_or_else(|| "—".into(), |t| log_elapsed(t - self.at))
    }

    pub(super) fn index(&self, browser: &Browser) -> Option<usize> {
        // A search can reload a different batch. Never retarget by row index alone.
        let (_, index) = browser.position(&Arc::downgrade(&browser.report), self.number)?;
        (Self::from_entry(&browser.report, index) == Some(*self)).then_some(index)
    }

    fn selector(self, browser: &Browser, ctx: &ViewContext<TerminalApp>) -> View {
        if !matches!(browser.origin, Origin::Saved(_)) {
            return View::empty();
        }
        let visit = browser.visit.clone();
        let seconds = browser.filter.window().map_or(0, |window| window.seconds);
        ComboBox::new()
            .grid_column(1)
            .automation_name("Timeline time window")
            .items_source(WINDOWS.map(|(label, _)| label))
            .selected_index(WINDOWS.iter().position(|&(_, s)| s == seconds))
            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                let Some(&(_, next)) = index.and_then(|i| WINDOWS.get(i)) else {
                    return Message::ControlIdle;
                };
                if next == seconds {
                    return Message::ControlIdle;
                }
                message(super::Action::Timing(Action {
                    visit: visit.clone(),
                    previous: Some(self),
                    change: Change::Window(next),
                }))
            }))
            .into()
    }

    pub(super) fn controls(self, browser: &Browser, ctx: &ViewContext<TerminalApp>) -> View {
        let jump = self.index(browser).is_some();
        let hint = if jump {
            "Show the reference event"
        } else {
            "The reference is outside the current results"
        };
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .column_spacing(6.0)
            .children((
                Button::new()
                    .automation_name("Go to timeline time reference")
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Left)
                    .is_enabled(jump)
                    .on_click(browser.timing_callback(Change::Go, ctx))
                    .content(
                        StackPanel::new().children((
                            TextBlock::new()
                                .text(format!("Time from event {}", self.number))
                                .text_wrapping(TextWrapping::Wrap)
                                .tooltip_with(title_tools::below(hint)),
                            caption(&self.at.with_timezone(&Local).to_rfc3339()),
                        )),
                    ),
                self.selector(browser, ctx),
                title_tools::button("Clear timeline time reference")
                    .grid_column(2)
                    .on_click(browser.timing_callback(Change::Clear, ctx))
                    .content(
                        FontIcon::new()
                            .glyph("\u{e711}")
                            .tooltip_with(title_tools::below("Hide elapsed times")),
                    ),
            ))
    }
}

impl Browser {
    pub(super) fn sync_window(&mut self) {
        if let Some(window) = self.filter.window() {
            self.filter
                .set_window(self.reference.map(|reference| Window {
                    reference,
                    ..window
                }));
        }
    }

    fn timing_callback(&self, change: Change, ctx: &ViewContext<TerminalApp>) -> Callback<()> {
        let visit = self.visit.clone();
        let previous = self.reference;
        ctx.callback(move |_| {
            message(super::Action::Timing(Action {
                visit: visit.clone(),
                previous,
                change,
            }))
        })
    }

    pub(super) fn time_heading(&self, hit: &Hit, heading: &str) -> View {
        let Some(reference) = self.reference else {
            return caption(heading).into();
        };
        Grid::new()
            .columns([GridLength::Auto, GridLength::STAR])
            .column_spacing(8.0)
            .children((
                TextBlock::new()
                    .text(reference.elapsed(hit))
                    .font_weight(FontWeight::SEMI_BOLD),
                caption(heading).grid_column(1),
            ))
    }

    pub(super) fn measure_button(&self, index: usize, ctx: &ViewContext<TerminalApp>) -> View {
        let Some(reference) = Reference::from_entry(&self.report, index) else {
            return View::empty();
        };
        if self.reference == Some(reference) {
            return View::empty();
        }
        title_tools::button("Measure from this timeline event")
            .grid_column(1)
            .is_enabled(self.can_review())
            .on_click(self.timing_callback(Change::Measure(index), ctx))
            .content(
                FontIcon::new()
                    .glyph("\u{e823}")
                    .tooltip_with(title_tools::below("Measure elapsed time from this event")),
            )
    }

    // Return a jump only for a reference which is still in the active results.
    pub(super) fn apply_timing(&mut self, action: Action) -> Option<usize> {
        if !Arc::ptr_eq(&self.visit, &action.visit) || self.reference != action.previous {
            return None;
        }
        match action.change {
            Change::Measure(index)
                if self.selected == Some(index)
                    && self.can_review()
                    && self.page_entries().any(|i| i == index) =>
            {
                self.reference = Some(Reference::from_entry(&self.report, index)?);
            }
            Change::Window(seconds) if matches!(self.origin, Origin::Saved(_)) => {
                let reference = self.reference?;
                self.filter
                    .set_window((seconds > 0).then_some(Window { reference, seconds }));
            }
            Change::Clear => self.reference = None,
            Change::Go => {
                let reference = self.reference?;
                reference.index(self)?;
                return Some(reference.number);
            }
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn timeline() -> Browser {
        let report = serde_json::from_value(json!({
            "format": "w11term-ssh-log-timeline-v1", "query": "x",
            "files": [{"path":"a"}, {"path":"b"}],
            "entry_offset": 100,
            "match_count": 3, "failed_files": 0, "next_after_entry": null,
            "timeline":[
                {"file_index":0,"line":3,"text":"early","timestamp":"2026-11-01T01:59:59.500-07:00"},
                {"file_index":1,"line":5,"text":"later","timestamp":"2026-11-01T01:00:00.125-08:00"},
                {"file_index":1,"line":7,"text":"unknown","timestamp":null}
            ]
        })).unwrap();
        Browser {
            visit: Arc::new(()),
            report: Arc::new(report),
            origin: Origin::Saved("timeline".into()),
            gaps: Default::default(),
            first: 0,
            selected: Some(1),
            reference: None,
            filter: Default::default(),
            sources: Default::default(),
        }
    }

    fn action(b: &Browser, change: Change) -> Action {
        Action {
            visit: b.visit.clone(),
            previous: b.reference,
            change,
        }
    }

    #[test]
    fn window_boundaries_preserve_fractional_seconds_and_exclude_unknown_times() {
        let mut b = timeline();
        let reference = Reference::from_entry(&b.report, 1).unwrap();
        let window = Window {
            reference,
            seconds: 5,
        };
        let row = &mut Arc::make_mut(&mut b.report).timeline[0];
        for (time, inside) in [
            ("2026-11-01T01:59:55.125-07:00", true),
            ("2026-11-01T08:59:55.124999999Z", false),
            ("2026-11-01T01:00:05.125-08:00", true),
            ("2026-11-01T09:00:05.125000001Z", false),
        ] {
            row.timestamp = Some(time.into());
            assert_eq!(window.contains(row), inside, "{time}");
        }
        assert!(!window.contains(&b.report.timeline[2]));
        assert_eq!(window.label("error"), "Within 5 s of event 102 · error");
        assert_eq!(window.label(""), "Within 5 s of event 102");
    }

    #[test]
    fn a_late_time_filter_cannot_override_text_edits_or_a_new_reference() {
        let mut b = timeline();
        b.apply_timing(action(&b, Change::Measure(1)));
        b.apply_timing(action(&b, Change::Window(5)));
        let stale = b.filter.advance(&b.report).1.unwrap();
        b.filter.set_query("early".into());
        assert!(b.filter.advance(&b.report).1.is_none());
        stale.compute(&b.report);
        let (_, current) = b.filter.advance(&b.report);
        assert!(b.filter.export_selection(&b.report).is_none());
        current.unwrap().compute(&b.report);
        assert!(b.filter.advance(&b.report).0);
        assert_eq!(b.filter.matches().unwrap(), [0]);
        assert!(!b.review_evidence().contains("later"));

        b.selected = Some(0);
        let stale_choice = action(&b, Change::Window(30));
        b.apply_timing(action(&b, Change::Measure(0)));
        b.sync_window();
        b.apply_timing(stale_choice);
        let window = b.filter.window().unwrap();
        assert_eq!(window.seconds, 5);
        assert_eq!(window.reference.number, 101);
        assert!(b.filter.pending(&b.report));
        b.filter.advance(&b.report).1.unwrap().compute(&b.report);
        b.filter.advance(&b.report);
        b.apply_timing(action(&b, Change::Clear));
        b.sync_window();
        assert!(b.filter.window().is_none());
        b.filter.advance(&b.report).1.unwrap().compute(&b.report);
        b.filter.advance(&b.report);
        assert_eq!(b.filter.matches().unwrap(), [0]);
        assert_eq!(b.filter.export_selection(&b.report).unwrap().0, "early");
    }

    #[test]
    fn pair_draft_keeps_reference_order_and_rejects_stale_or_hidden_events() {
        let mut b = timeline();
        assert!(b.review_pair().is_none());
        b.apply_timing(action(&b, Change::Measure(1)));
        assert!(b.review_pair().is_none());
        b.selected = Some(2);
        assert!(b.review_pair().is_none());
        b.selected = Some(0);
        let pair = b.review_pair().unwrap();
        let text = pair.draft(&b).unwrap();
        assert_eq!(
            text.lines()
                .filter(|s| s.starts_with("[event:"))
                .collect::<Vec<_>>(),
            [
                "[event:102] Source 2 · Line 5 · +0 ms | later",
                "[event:101] Source 1 · Line 3 · -625 ms · selected | early",
            ]
        );
        assert!(!text.contains("unknown") && !text.contains("2026-"));
        b.apply_timing(action(&b, Change::Clear));
        assert!(pair.draft(&b).is_none());
        b.selected = Some(1);
        b.apply_timing(action(&b, Change::Measure(1)));
        b.selected = Some(0);
        b.filter.set_query("early".into());
        let scan = b.filter.advance(&b.report).1.unwrap();
        assert!(pair.draft(&b).is_none());
        scan.compute(&b.report);
        b.filter.advance(&b.report);
        assert!(b.review_pair().is_none() && pair.draft(&b).is_none());
    }

    #[test]
    fn times_cross_files_and_the_fall_back_hour_without_affecting_review() {
        let mut b = timeline();
        let draft = b.review_evidence();
        b.apply_timing(action(&b, Change::Measure(1)));
        let r = b.reference.unwrap();
        assert_eq!(r.number, 102);
        assert_eq!(r.elapsed(&b.report.timeline[0]), "−0.625 s");
        assert_eq!(r.elapsed(&b.report.timeline[1]), "0 s");
        assert_eq!(r.elapsed(&b.report.timeline[2]), "—");
        assert_eq!(b.review_evidence(), draft);
        assert_eq!(b.apply_timing(action(&b, Change::Go)), Some(102));
        b.selected = Some(2);
        b.apply_timing(action(&b, Change::Measure(2)));
        assert!(b.reference == Some(r));
        let old_clear = action(&b, Change::Clear);
        b.selected = Some(0);
        b.apply_timing(action(&b, Change::Measure(0)));
        b.apply_timing(old_clear);
        assert_eq!(
            b.reference.unwrap().elapsed(&b.report.timeline[1]),
            "+0.625 s"
        );
        b.apply_timing(action(&b, Change::Clear));
        assert!(b.reference.is_none());
    }

    #[test]
    fn a_filter_can_hide_the_reference_without_rebinding_the_jump() {
        let mut b = timeline();
        let old_action = action(&b, Change::Measure(1));
        b.visit = Arc::new(());
        b.apply_timing(old_action);
        assert!(b.reference.is_none());
        b.apply_timing(action(&b, Change::Measure(1)));
        b.filter.set_query("early".into());
        let job = b.filter.advance(&b.report).1.unwrap();
        assert_eq!(b.apply_timing(action(&b, Change::Go)), None);
        job.compute(&b.report);
        b.filter.advance(&b.report);
        assert_eq!(b.page_entries().collect::<Vec<_>>(), [0]);
        assert_eq!(b.apply_timing(action(&b, Change::Go)), None);
        assert_eq!(
            b.reference.unwrap().elapsed(&b.report.timeline[0]),
            "−0.625 s"
        );
        b.filter.set_query(String::new());
        b.filter.advance(&b.report);
        assert_eq!(b.apply_timing(action(&b, Change::Go)), Some(102));
        Arc::make_mut(&mut b.report).timeline[1].file_index = 0;
        assert_eq!(b.apply_timing(action(&b, Change::Go)), None);
    }
}
