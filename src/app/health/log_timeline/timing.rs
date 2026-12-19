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

#[derive(Clone, Copy)]
enum Change {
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

    fn can_jump(&self, browser: &Browser) -> bool {
        // A search can reload a different batch. Never retarget by row index alone.
        browser
            .position(&Arc::downgrade(&browser.report), self.number)
            .is_some_and(|(_, index)| Self::from_entry(&browser.report, index) == Some(*self))
    }

    pub(super) fn controls(self, browser: &Browser, ctx: &ViewContext<TerminalApp>) -> View {
        let jump = self.can_jump(browser);
        let hint = if jump {
            "Show the reference event"
        } else {
            "The reference is outside the current results"
        };
        Grid::new()
            .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
            .column_spacing(6.0)
            .children((
                Button::new()
                    .automation_name("Go to timeline time reference")
                    .is_enabled(jump)
                    .on_click(browser.timing_callback(Change::Go, ctx))
                    .content(
                        TextBlock::new()
                            .text(format!("Time from event {}", self.number))
                            .tooltip_with(title_tools::below(hint)),
                    ),
                caption(&self.at.with_timezone(&Local).to_rfc3339())
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Center),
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
            Change::Clear => self.reference = None,
            Change::Go => {
                let reference = self.reference?;
                return reference.can_jump(self).then_some(reference.number);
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
